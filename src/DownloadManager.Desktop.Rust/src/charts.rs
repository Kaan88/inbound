//! Alternative B charts. Coordinates are logical pixels; the caller owns history
//! and keeps a separate scale per visible time window.

use mdshared_ui::gfx::{Face, Painter, Path, Rect, Rgb};
use mdshared_ui::live_chart::Plot;
use std::time::Duration;

fn accent(dark: bool) -> Rgb {
    if dark { [74, 163, 240] } else { [31, 111, 197] }
}

fn track(dark: bool) -> Rgb {
    if dark { [56; 3] } else { [220; 3] }
}

fn muted(dark: bool) -> Rgb {
    if dark { [163; 3] } else { [92; 3] }
}

fn positive(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn peak(samples: &[(f64, f64)], compact: bool) -> f64 {
    samples
        .iter()
        .map(|&(down, up)| {
            if compact {
                positive(down)
            } else {
                positive(down).max(positive(up))
            }
        })
        .fold(0.0, f64::max)
}

// UI.B23: round binary-unit steps, starting at 1 KB/s. Return the previous
// step as well so crossing a boundary never forces an immediate shrink.
fn steps(value: f64) -> (f64, f64) {
    let value = positive(value);
    let mut unit = 1024.0_f64;
    let mut lower = unit;
    loop {
        for factor in [
            1., 2., 4., 6., 8., 10., 20., 40., 60., 80., 100., 200., 400., 600., 800.,
        ] {
            let top = (unit * factor).min(f64::MAX);
            if top >= value {
                return (lower, top);
            }
            lower = top;
        }
        unit *= 1024.0;
    }
}

/// Reset to `Default` when switching periods. Pass the result of `update`
/// as `speed`'s ceiling. Growth is immediate; a sustained dip takes one
/// step after five seconds, then another every three seconds.
#[derive(Default)]
pub struct SpeedScale {
    top: f64,
    below_since: Option<Duration>,
}

impl SpeedScale {
    /// `now` is elapsed time on a monotonic clock, independent of frame rate.
    pub fn update(&mut self, samples: &[(f64, f64)], now: Duration) -> f64 {
        let high = peak(samples, false);
        let (lower, _) = steps(self.top);
        if self.top == 0.0 || high > self.top {
            self.top = steps(high).1;
            self.below_since = None;
        } else if self.top == lower || high > lower * 0.85 {
            self.below_since = None;
        } else {
            let since = *self.below_since.get_or_insert(now);
            if now < since {
                self.below_since = Some(now);
            } else if now - since >= Duration::from_secs(5) {
                self.top = lower;
                self.below_since = Some(now - Duration::from_secs(2));
            }
        }
        self.top
    }
}

fn rate(bytes: f64) -> String {
    let mut n = positive(bytes);
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB", "PB", "EB"] {
        if n < 1024.0 {
            break;
        }
        n /= 1024.0;
        unit = next;
    }
    if n.fract() == 0.0 {
        format!("{n:.0} {unit}/s")
    } else {
        format!("{n:.1} {unit}/s")
    }
}

fn sample_at(plot: Rect, count: usize, x: f32) -> Option<usize> {
    if count == 0 || plot.w <= 0.0 || !x.is_finite() {
        return None;
    }
    let ratio = ((x - plot.x) / plot.w).clamp(0.0, 1.0);
    Some(((count - 1) as f64 * f64::from(ratio)).round() as usize)
}

/// Fill below the download trace, using the same oldest-first samples as draw_line.
pub(crate) fn fill_download(p: &mut Painter<'_>, plot: Plot, values: &[f64], ink: Rgb) {
    fill_samples(p, plot, values.iter().copied(), ink);
}

fn fill_samples(
    p: &mut Painter<'_>,
    plot: Plot,
    values: impl ExactSizeIterator<Item = f64>,
    ink: Rgb,
) {
    let count = values.len();
    if count < 2 || plot.intervals == 0 {
        return;
    }
    let bottom = plot.area.bottom();
    let mut area = Path::new();
    let mut previous = None;
    let mut open = false;
    let mut has_area = false;
    // Start only on a connected pair. Close each run at its own baseline
    // before a gap, keeping isolated measurements and flat zero runs clear.
    for (i, value) in values.enumerate() {
        let point = plot.point(count - 1 - i, value);
        if let Some((x, y)) = previous {
            if let Some((next_x, next_y)) = point {
                if !open && (y < bottom || next_y < bottom) {
                    area = area.move_to(x, bottom).line_to(x, y);
                    open = true;
                    has_area = true;
                }
                if open {
                    area = area.line_to(next_x, next_y);
                }
            } else if open {
                area = area.line_to(x, bottom).close();
                open = false;
            }
        }
        previous = point;
    }
    if open && let Some((x, _)) = previous {
        area = area.line_to(x, bottom).close();
    }
    if has_area {
        let clip = p.clip(plot.area);
        p.fill_path(&area, ink, 0.12);
        p.restore(clip);
    }
}

/// Paint one-second (download, upload) pairs in bytes/s, oldest first.
/// `hover` is the pointer's absolute logical x in the same space as `rect`.
/// A nonpositive ceiling auto-fits. Compact mode is the 48×14 down sparkline.
pub fn speed(
    p: &mut Painter<'_>,
    rect: Rect,
    samples: &[(f64, f64)],
    ceiling: f64,
    hover: Option<f32>,
    compact: bool,
    dark: bool,
) {
    speed_history(p, rect, samples, 1, ceiling, hover, compact, dark);
}

/// As `speed`, with the Host's explicit `IntervalSeconds` for bucketed data.
#[allow(clippy::too_many_arguments)]
pub fn speed_history(
    p: &mut Painter<'_>,
    rect: Rect,
    samples: &[(f64, f64)],
    interval_seconds: u32,
    ceiling: f64,
    hover: Option<f32>,
    compact: bool,
    dark: bool,
) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let clip = p.clip(rect);
    let high = peak(samples, compact);
    let top = if positive(ceiling) > 0.0 && ceiling >= high {
        ceiling
    } else {
        steps(high).1
    };
    let down = accent(dark);
    let up = if dark { [240, 163, 94] } else { [179, 92, 0] };
    let mut plot = rect;
    let age = |index: usize| {
        let seconds = (samples.len().saturating_sub(index + 1) as u64)
            .saturating_mul(interval_seconds.max(1) as u64);
        match seconds {
            0 => "Now".to_owned(),
            1..60 => format!("−{seconds}s"),
            _ if seconds.is_multiple_of(60) => format!("−{} min", seconds / 60),
            _ => format!("−{}:{:02}", seconds / 60, seconds % 60),
        }
    };
    if !compact && rect.w >= 180.0 && rect.h >= 48.0 {
        let label = rate(top);
        let margin = p.measure(Face::Ui, 10.0, &label) + 8.0;
        if margin < rect.w / 2.0 {
            plot = Rect::new(
                rect.x + margin,
                rect.y + 6.0,
                rect.w - margin,
                rect.h - 21.0,
            );
            for (y, text) in [(plot.y, label.as_str()), (plot.bottom(), "0")] {
                p.text_center(
                    Face::Ui,
                    10.0,
                    Rect::new(rect.x, y - 6.0, margin - 6.0, 12.0),
                    text,
                    muted(dark),
                );
            }
            if samples.len() > 1 {
                p.text_center(
                    Face::Ui,
                    10.0,
                    Rect::new(plot.x - 32.0, plot.bottom() + 2.0, 64.0, 13.0),
                    &age(0),
                    muted(dark),
                );
            }
            p.text_center(
                Face::Ui,
                10.0,
                Rect::new(plot.right() - 26.0, plot.bottom() + 2.0, 26.0, 13.0),
                "Now",
                muted(dark),
            );
        }
    }
    if !compact {
        for y in [plot.y, plot.cy(), plot.bottom() - p.px()] {
            for i in 0..(plot.w / 7.0).ceil() as usize {
                p.fill(
                    Rect::new(plot.x + i as f32 * 7.0, y, 4.0, p.px()),
                    track(dark),
                );
            }
        }
    }
    let x = |i: usize| {
        if samples.len() <= 1 {
            plot.right()
        } else {
            plot.x + plot.w * (i as f32 / (samples.len() - 1) as f32)
        }
    };
    let inset = (plot.h / 2.0).min(if compact { 2.0 } else { 1.0 });
    let y = |v: f64| plot.bottom() - inset - (positive(v) / top) as f32 * (plot.h - 2.0 * inset);
    // HTTP Inspector charts are compact too. Leave the 14 DIP status and
    // 31 DIP package sparklines stroke-only. Batch all runs into one fill.
    if !compact || rect.h >= 32.0 {
        let geometry = Plot {
            area: Rect::new(plot.x, plot.y + inset, plot.w, plot.h - 2.0 * inset),
            intervals: samples.len().saturating_sub(1),
            offset: 0.0,
            min: 0.0,
            max: top,
        };
        fill_samples(p, geometry, samples.iter().map(|s| s.0), down);
    }
    let dot =
        |p: &mut Painter<'_>, i, v, c| p.rbox(Rect::new(x(i) - 2.5, y(v) - 2.5, 5.0, 5.0), 2.5, c);
    for upload in [false, true] {
        if upload && (compact || !samples.iter().any(|s| positive(s.1) > 0.0)) {
            break;
        }
        let color = if upload { up } else { down };
        let mut path = Path::new();
        let mut previous = None;
        let mut has_line = false;
        for (i, &(d, u)) in samples.iter().enumerate() {
            let value = if upload { u } else { d };
            // Unknown intervals are gaps, not samples at zero. Start a new
            // path after each gap and retain isolated measurements as dots.
            if !value.is_finite() {
                previous = None;
                continue;
            }
            if previous.is_none()
                && !samples
                    .get(i + 1)
                    .is_some_and(|&(d, u)| (if upload { u } else { d }).is_finite())
            {
                dot(p, i, value, color);
            }
            path = if previous.is_none() {
                path.move_to(x(i), y(value))
            } else {
                has_line = true;
                path.line_to(x(i), y(value))
            };
            previous = Some(i);
        }
        if has_line {
            p.stroke_path(&path, if compact || upload { 1.6 } else { 2.0 }, color, 1.0);
        }
    }
    if let Some(i) = hover.and_then(|v| sample_at(plot, samples.len(), v)) {
        let (d, u) = samples[i];
        p.fill(
            Rect::new(x(i).min(plot.right() - p.px()), plot.y, p.px(), plot.h),
            muted(dark),
        );
        if d.is_finite() {
            dot(p, i, d, down);
        }
        if !compact && d.is_finite() {
            p.fill_a(Rect::new(plot.x, y(d), plot.w, p.px()), muted(dark), 0.55);
        }
        if !compact && u.is_finite() {
            dot(p, i, u, up);
        }
        if !compact || rect.h >= 24. {
            let value = |v: f64| {
                if v.is_finite() {
                    rate(v)
                } else {
                    "—".to_owned()
                }
            };
            let text = if compact {
                format!("{}   ↓ {}", age(i), value(d))
            } else {
                format!("{}   ↓ {}   ↑ {}", age(i), value(d), value(u))
            };
            let w = (p.measure(Face::Ui, 11.0, &text) + 14.0).min(rect.w);
            let left = if x(i) + 8.0 + w <= rect.right() {
                x(i) + 8.0
            } else {
                (x(i) - 8.0 - w).max(rect.x)
            };
            let tip = Rect::new(left, rect.y, w, 22.0);
            p.frame(tip, 4.0, if dark { [44; 3] } else { [252; 3] }, track(dark));
            p.text_center(Face::Ui, 11.0, tip, &text, ink(dark));
        }
    }
    p.restore(clip);
}

fn ink(dark: bool) -> Rgb {
    if dark { [230; 3] } else { [27; 3] }
}

/// Progress in [0,1], with a centered percentage.
pub fn ring(p: &mut Painter<'_>, rect: Rect, fraction: f64, color: Rgb, dark: bool) {
    captioned_ring(p, rect, fraction, color, "", dark);
}

/// Inspector variant with a short caption such as the transfer protocol.
pub fn captioned_ring(
    p: &mut Painter<'_>,
    rect: Rect,
    fraction: f64,
    color: Rgb,
    caption: &str,
    dark: bool,
) {
    let s = rect.w.min(rect.h) / 92.0;
    if s <= 0.0 {
        return;
    }
    let f = positive(fraction).min(1.0);
    let (cx, cy) = (rect.cx(), rect.cy());
    p.ring(cx, cy, 38.0 * s, 7.0 * s, track(dark), 1.0);
    p.arc(cx, cy, 38.0 * s, 7.0 * s, 0.0, f as f32, color, 1.0);
    if rect.w.min(rect.h) < 36.0 {
        return;
    }
    let tenths = if f == 1.0 {
        1000
    } else {
        ((f * 1000.0).round() as u32).min(999)
    };
    let pct = format!("{}%", tenths as f64 / 10.0);
    let offset = if caption.is_empty() { 0.0 } else { 6.0 * s };
    p.text_center(
        Face::Semibold,
        14.0 * s,
        Rect::new(cx - 34.0 * s, cy - offset - 9.0 * s, 68.0 * s, 18.0 * s),
        &pct,
        ink(dark),
    );
    if !caption.is_empty() {
        let label = p.elide(Face::Ui, 9.5 * s, caption, 64.0 * s);
        p.text_center(
            Face::Ui,
            9.5 * s,
            Rect::new(cx - 32.0 * s, cy + 3.0 * s, 64.0 * s, 12.0 * s),
            &label,
            muted(dark),
        );
    }
}

/// Host SegmentDto byte offsets (inclusive end); completed is a byte count.
#[derive(Clone, Copy, Debug)]
pub struct SegmentRange {
    pub start: u64,
    pub end: u64,
    pub completed: u64,
}

impl SegmentRange {
    fn bounds(self, total: u64) -> Option<(u64, u64, u64)> {
        let end = self.end.saturating_add(1).min(total);
        let done = self.start.saturating_add(self.completed).min(end);
        (self.start < end).then_some((self.start, done, end))
    }
}

// Clip the same rounded silhouette at the two ends; interior cells are square.
fn stripe(
    p: &mut Painter<'_>,
    r: Rect,
    left: f32,
    right: f32,
    radius: f32,
    color: Rgb,
    alpha: f32,
) {
    if right <= left {
        return;
    }
    let cell = Rect::new(left, r.y, right - left, r.h);
    if left < r.x + radius || right > r.right() - radius {
        let clip = p.clip(cell);
        p.rbox_a(r, radius, color, alpha);
        p.restore(clip);
    } else {
        p.fill_a(cell, color, alpha);
    }
}

/// Tint each assigned range, leaving unassigned holes neutral. A solid
/// leading strip shows the committed bytes independently of the lane tint.
pub fn segments(p: &mut Painter<'_>, rect: Rect, total: u64, ranges: &[SegmentRange], dark: bool) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    p.rbox(rect, 3.0, track(dark));
    let x = |byte: u64| rect.x + rect.w * (byte as f64 / total as f64) as f32;
    for (i, range) in ranges.iter().enumerate() {
        let Some((start, done, end)) = range.bounds(total) else {
            continue;
        };
        let gap = if end < total && x(end) - x(start) >= 2.0 {
            1.0
        } else {
            0.0
        };
        stripe(
            p,
            rect,
            x(start),
            x(end) - gap,
            3.0,
            accent(dark),
            0.35 + 0.2 * (i % 4) as f32,
        );
        if done > start {
            let h = rect.h.min(2.);
            stripe(
                p,
                Rect::new(rect.x, rect.bottom() - h, rect.w, h),
                x(start),
                x(done).min(x(end) - gap),
                1.,
                if dark { [189, 224, 255] } else { [0, 58, 112] },
                1.,
            );
        }
        if gap > 0.0 {
            stripe(
                p,
                rect,
                x(end) - gap,
                x(end),
                3.0,
                if dark { [32; 3] } else { [243; 3] },
                1.0,
            );
        }
    }
}

fn bucket(i: usize, count: usize, total: usize) -> usize {
    (i as u128 * total as u128 / count as u128) as usize
}

/// One flag per piece in file order. When pieces outnumber cells, opacity
/// represents the owned share of each bucket. `cell_px` is a logical width.
pub fn pieces(p: &mut Painter<'_>, rect: Rect, have: &[bool], cell_px: f32, dark: bool) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    p.rbox(rect, 4.0, track(dark));
    let count = have
        .len()
        .min(((rect.w / cell_px.max(p.px())).floor() as usize).max(1));
    let x = |i: usize| rect.x + rect.w * (i as f32 / count as f32);
    for i in 0..count {
        let group = &have[bucket(i, count, have.len())..bucket(i + 1, count, have.len())];
        let share = group.iter().filter(|&&v| v).count() as f32 / group.len() as f32;
        if share > 0.0 {
            stripe(
                p,
                rect,
                x(i),
                x(i + 1),
                4.0,
                accent(dark),
                share * if i % 2 == 0 { 0.95 } else { 0.6 },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_fill_tracks_fractional_offset_and_clips_both_edges() {
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bmp = mdshared_text::Bitmap::new(120, 50);
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.);
        let plot = Plot {
            area: Rect::new(20., 5., 80., 40.),
            intervals: 4,
            offset: 0.5,
            min: 0.,
            max: 10.,
        };
        p.fill(Rect::new(0., 0., 120., 50.), [0; 3]);
        fill_download(&mut p, plot, &[8., 8., f64::NAN, 8., 8., 8.], [255; 3]);
        let tinted = |x: usize| bmp.pixels[(30 * 120 + x) * 4] > 0;
        assert!(tinted(21) && tinted(29) && tinted(71) && tinted(99));
        assert!(!tinted(19) && !tinted(31) && !tinted(69) && !tinted(101));
    }

    #[test]
    fn inspector_tints_only_connected_downloads_and_leaves_sparklines_clear() {
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let gap = f64::NAN;
        let samples = [8., 8., gap, 8., gap, gap, 8., 8.].map(|v| (v, 9.));
        for (height, compact, filled) in [
            (14, true, false),
            (31, true, false),
            (40, true, true),
            (44, false, true),
        ] {
            let mut bmp = mdshared_text::Bitmap::new(140, height);
            let mut p = Painter::new(&mut bmp, &mut gfx, 1.);
            let rect = Rect::new(0., 0., 140., height as f32);
            p.fill(rect, [0; 3]);
            speed(&mut p, rect, &samples, 10., None, compact, true);
            let blue = |x: usize| bmp.pixels[(height as usize * 3 / 4 * 140 + x) * 4];
            for x in [10, 130] {
                assert_eq!(blue(x) > 0, filled);
                assert!(blue(x) < 60);
            }
            for x in [40, 60, 100] {
                assert_eq!(blue(x), 0);
            }
        }
    }

    #[test]
    fn scale_tracks_both_directions_and_delays_each_drop() {
        let mut scale = SpeedScale::default();
        let mut tick = |sec, up| scale.update(&[(0.0, up)], Duration::from_secs(sec));
        assert_eq!(tick(0, 2049.0), 4096.0);
        assert_eq!(tick(1, 0.0), 4096.0);
        assert_eq!(tick(6, 1800.0), 4096.0); // near the lower boundary resets the timer
        assert_eq!(tick(7, 0.0), 4096.0);
        assert_eq!(tick(11, 0.0), 4096.0);
        assert_eq!(tick(12, 0.0), 2048.0);
        assert_eq!(tick(14, 0.0), 2048.0);
        assert_eq!(tick(15, 0.0), 1024.0);
        assert_eq!(tick(16, 900.0 * 1024.0), 1048576.0);
    }

    #[test]
    fn invalid_samples_and_extremes() {
        assert_eq!(peak(&[(f64::NAN, -1.0), (1.0, f64::INFINITY)], false), 1.0);
        assert_eq!(peak(&[(100.0, 500.0)], true), 100.0);
        assert_eq!(steps(peak(&[], false)).1, 1024.0);
        assert_eq!(steps(f64::MAX).1, f64::MAX);
    }

    #[test]
    fn hover_snaps_in_plot_coordinates() {
        let plot = Rect::new(50.0, 2.0, 100.0, 50.0);
        assert_eq!(sample_at(plot, 0, 50.0), None);
        assert_eq!(sample_at(plot, 1, 150.0), Some(0));
        assert_eq!(sample_at(plot, 5, 0.0), Some(0));
        assert_eq!(sample_at(plot, 5, 111.0), Some(2));
        assert_eq!(sample_at(plot, 5, 200.0), Some(4));
        assert_eq!(sample_at(plot, 5, f32::NAN), None);
    }

    #[test]
    fn inclusive_segments_clip_completed_bytes_without_overflow() {
        let span = SegmentRange {
            start: 7,
            end: 7,
            completed: 1,
        };
        assert_eq!(span.bounds(8), Some((7, 8, 8)));
        assert_eq!(span.bounds(0), None);
        assert_eq!(SegmentRange { end: 6, ..span }.bounds(8), None);
        let tail = SegmentRange {
            start: 7,
            end: u64::MAX,
            completed: u64::MAX,
        };
        assert_eq!(tail.bounds(10), Some((7, 10, 10)));
        assert_eq!(
            SegmentRange {
                completed: 1,
                ..tail
            }
            .bounds(10),
            Some((7, 8, 10))
        );
    }

    #[test]
    fn uneven_piece_buckets_cover_every_piece_once() {
        assert_eq!(
            (0..=3).map(|i| bucket(i, 3, 11)).collect::<Vec<_>>(),
            [0, 3, 7, 11]
        );
        assert_eq!(bucket(3, 3, usize::MAX), usize::MAX);
    }
}

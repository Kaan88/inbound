//! Aggregate history. The shell owns expansion and the collapsed summary.
//! Request on connect, expand and once per active second (including the final
//! stop). No idle timer: the Host backfills silent seconds on the next read.
use crate::{charts, list};
use mdshared_ui::gfx::{Face::Ui, Painter, Path, Rect, Rgb};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const PERIODS: [(u32, &str); 4] = [
    (60, "1 min"),
    (300, "5 min"),
    (1800, "30 min"),
    (3600, "1 h"),
];
const SCROLL_DURATION: Duration = Duration::from_secs(1);
const MAX_SCROLL_SLOTS: usize = 3;
const FRAME_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Clone, Copy, Debug)]
struct Scroll {
    from: f64,
    start: Instant,
    duration: Duration,
}

impl Scroll {
    fn offset(self, now: Instant, reduced_motion: bool) -> f64 {
        if reduced_motion || self.from <= 0. || self.duration.is_zero() {
            return 0.;
        }
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= self.duration {
            return 0.;
        }
        let progress = elapsed.as_secs_f64() / self.duration.as_secs_f64();
        (self.from * (1. - progress)).max(0.)
    }
}

pub(super) struct Graph {
    seconds: u32,
    interval: u32,
    end: Option<i64>,
    received: Instant,
    samples: Vec<(f64, f64)>,
    carry: Vec<(f64, f64)>,
    scroll: Option<Scroll>,
    live_upload: Option<f64>,
    scale: charts::SpeedScale,
    epoch: Instant,
    pointer: Option<(f32, f32)>,
    plot: Rect,
    plot_pixels: f64,
    pub(super) skipped_plot: bool,
}

impl Default for Graph {
    fn default() -> Self {
        Self {
            seconds: 1800,
            interval: 1,
            end: None,
            received: Instant::now(),
            samples: Vec::new(),
            carry: Vec::new(),
            scroll: None,
            live_upload: None,
            scale: Default::default(),
            epoch: Instant::now(),
            pointer: None,
            plot: Rect::default(),
            plot_pixels: 0.,
            skipped_plot: false,
        }
    }
}

fn positive(value: f64) -> f64 {
    if value.is_finite() { value.max(0.) } else { 0. }
}

fn axis_age(seconds: u64) -> String {
    match seconds {
        0 => "Now".to_owned(),
        1..60 => format!("−{seconds}s"),
        _ if seconds.is_multiple_of(60) => format!("−{} min", seconds / 60),
        _ => format!("−{}:{:02}", seconds / 60, seconds % 60),
    }
}

fn hover_age(plot: Rect, slots: usize, offset: f64, pointer_x: f32) -> usize {
    if slots == 0 || plot.w <= 0. || !pointer_x.is_finite() {
        return 0;
    }
    let ratio = ((pointer_x - plot.x) / plot.w).clamp(0., 1.);
    let pos = f64::from(ratio) * slots as f64;
    let max_age = slots + offset.floor() as usize;
    let min_age = (offset.ceil() as usize).min(max_age);
    let exact = slots as f64 + offset - pos;
    exact.round().clamp(min_age as f64, max_age as f64) as usize
}

fn sample(value: &Value) -> f64 {
    value.as_u64().map_or(f64::NAN, |n| n as f64)
}

fn ago(seconds: usize) -> String {
    match seconds {
        0 | 1 => "now".into(),
        2..60 => format!("{seconds} s ago"),
        60..3600 => format!("{} min {:02} s ago", seconds / 60, seconds % 60),
        _ => format!("{} h {:02} min ago", seconds / 3600, seconds / 60 % 60),
    }
}

#[cfg(windows)]
fn local_clock(seconds: i64) -> Option<String> {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(file: *const FILETIME, utc: *mut SYSTEMTIME) -> i32;
        fn SystemTimeToTzSpecificLocalTimeEx(
            zone: *const std::ffi::c_void,
            utc: *const SYSTEMTIME,
            local: *mut SYSTEMTIME,
        ) -> i32;
    }
    let ticks = u64::try_from(seconds.checked_add(11_644_473_600)?)
        .ok()?
        .checked_mul(10_000_000)?;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    // SAFETY: SYSTEMTIME is all integer fields. Both outputs are writable for
    // the calls; a null zone selects this PC's dynamic daylight-saving rules.
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&file, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut local) == 0
        {
            return None;
        }
        Some(format!(
            "{:02}:{:02}:{:02}",
            local.wHour, local.wMinute, local.wSecond
        ))
    }
}

#[cfg(not(windows))]
fn local_clock(seconds: i64) -> Option<String> {
    let t = seconds.rem_euclid(86400);
    Some(format!(
        "{:02}:{:02}:{:02} UTC",
        t / 3600,
        t / 60 % 60,
        t % 60
    ))
}

// Match charts::speed_history's axis label, including its measured gutter.
fn label(mut n: f64) -> String {
    if !n.is_finite() {
        return "—".into();
    }
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB", "PB", "EB"] {
        if n < 1024. {
            break;
        }
        n /= 1024.;
        unit = next;
    }
    if n.fract() == 0. {
        format!("{n:.0} {unit}/s")
    } else {
        format!("{n:.1} {unit}/s")
    }
}

fn summary(samples: &[(f64, f64)]) -> [f64; 4] {
    let (mut sum, mut count, mut peak) = (0., 0., 0_f64);
    for &(down, _) in samples {
        if down.is_finite() {
            sum += down;
            count += 1.;
            peak = peak.max(down);
        }
    }
    let &(down, up) = samples.last().unwrap_or(&(f64::NAN, f64::NAN));
    [
        down,
        sum / count,
        if count > 0. { peak } else { f64::NAN },
        up,
    ]
}

impl Graph {
    /// Pass the unfiltered Host snapshot and Host Unix time in seconds.
    /// A seed's UpdatedAt does not advance when its upload changes.
    pub(super) fn sync_upload(&mut self, jobs: &[Value], host_now: f64) {
        let mut total = None;
        for job in jobs {
            let torrent = &job["torrent"];
            if !torrent.is_object() {
                continue;
            }
            let state = job["state"].as_str().unwrap_or_default();
            let seed = state == "completed" && torrent["seeding"] == true;
            let active = matches!(
                state,
                "connecting" | "downloading" | "verifying" | "retryWaiting"
            );
            if !seed && !active {
                continue;
            }
            let sum = total.get_or_insert(0.);
            if seed
                || job["updatedAt"]
                    .as_str()
                    .and_then(list::timestamp)
                    .is_some_and(|updated| host_now - updated <= 10.)
            {
                *sum += torrent["uploadRate"].as_f64().unwrap_or_default().max(0.);
            }
        }
        if self.live_upload.is_some() != total.is_some() {
            self.scale = Default::default();
        }
        self.live_upload = total;
    }

    fn upload_figure(&self, sampled: f64) -> Option<f64> {
        self.live_upload
            .map(|live| if sampled.is_finite() { sampled } else { live })
    }

    fn header_layout(area: Rect) -> Option<(bool, f32, f32)> {
        if area.w < 240. || area.h < 156. {
            return None;
        }
        let narrow = area.w < 720.;
        let rows = if area.w < 480. {
            3.
        } else if narrow {
            2.
        } else {
            1.
        };
        Some((narrow, rows, 8. + rows * 24.))
    }

    pub(super) fn panel_height(area: Rect, collapsed: bool) -> f32 {
        let Some((_, _, header)) = Self::header_layout(area) else {
            return 0.;
        };
        if collapsed {
            header
        } else {
            (header + 96.).min(area.h - 32.).max(header + 54.)
        }
    }

    fn slots(&self) -> usize {
        (self.seconds / self.interval) as usize
    }

    fn scroll_offset_at(&self, now: Instant, reduced_motion: bool) -> f64 {
        if self.slots() == 0 || self.samples.is_empty() {
            return 0.;
        }
        self.scroll
            .map_or(0., |scroll| scroll.offset(now, reduced_motion))
    }

    fn next_frame_at(&self, now: Instant, reduced_motion: bool) -> Option<Instant> {
        let scroll = self.scroll?;
        if reduced_motion || self.slots() == 0 || self.samples.is_empty() {
            return None;
        }
        let end = scroll.start + scroll.duration;
        Some(if now >= end {
            now
        } else {
            // A second of history on a wide time range often moves less
            // than two device pixels. Use subpixel steps (up to 0.75 px), keeping
            // the usual cadence for fast motion and the exact final frame.
            let pixels = self.plot_pixels * scroll.from / self.slots() as f64;
            let step = if pixels > 0. {
                scroll
                    .duration
                    .div_f64((pixels / 0.75).ceil().max(1.))
                    .max(FRAME_INTERVAL)
            } else {
                FRAME_INTERVAL
            };
            // A list repaint between ticks must not push the next tick
            // back by another step. Anchor deadlines to the scroll.
            let elapsed = now.saturating_duration_since(scroll.start);
            let ticks = elapsed.as_nanos() / step.as_nanos() + 1;
            let next = (scroll.start + step * ticks as u32).min(end);
            if end - next < FRAME_INTERVAL {
                end
            } else {
                next
            }
        })
    }

    /// Next monotonic deadline for a smooth-scroll repaint (up to ~60 Hz), or `None`
    /// when settled, idle, empty, or reduced motion is enabled. Remains `Some`
    /// until the final settled (`offset == 0`) frame has been drawn.
    pub(super) fn next_frame(&self, now: Instant) -> Option<Instant> {
        self.next_frame_at(now, mdshared_ui::platform::motion_reduced())
    }

    /// Immediately settle any in-flight smooth scroll (e.g. on minimize, hide,
    /// collapse, close, or disconnect).
    pub(super) fn cancel_scroll(&mut self) {
        self.scroll = None;
        self.carry.clear();
    }

    pub(super) fn request(&self) -> (&'static str, Value) {
        ("speed.history", json!({}))
    }

    pub(super) fn action(&mut self, id: &str) -> bool {
        let Some(seconds) = id.strip_prefix("graph:").and_then(|s| s.parse().ok()) else {
            return false;
        };
        if !PERIODS.iter().any(|&(s, _)| s == seconds) {
            return false;
        }
        if self.seconds != seconds {
            self.seconds = seconds;
            self.scale = Default::default();
            self.cancel_scroll();
        }
        true
    }

    pub(super) fn host_now(&self) -> f64 {
        self.end.map_or_else(list::now, |end| {
            end as f64 + self.received.elapsed().as_secs_f64()
        })
    }

    pub(super) fn reply(&mut self, kind: &str, body: &Value) -> bool {
        self.reply_at(
            kind,
            body,
            Instant::now(),
            mdshared_ui::platform::motion_reduced(),
        )
    }

    fn reply_at(&mut self, kind: &str, body: &Value, now: Instant, reduced_motion: bool) -> bool {
        if kind != "speed.historyResult" || !body["jobId"].is_null() {
            return false;
        }
        let Some(down) = body["bytesPerSecond"].as_array() else {
            return false;
        };
        let interval = body.get("intervalSeconds").map_or(Some(1), Value::as_u64);
        let Some(interval @ 1..=3600) = interval else {
            return false;
        };
        let up = body["uploadBytesPerSecond"]
            .as_array()
            .filter(|v| v.len() == down.len());
        let new_interval = interval as u32;
        let new_end = body["start"]
            .as_str()
            .and_then(list::timestamp)
            .filter(|t| t.is_finite() && t.abs() < 1e12)
            .map(|t| t.floor() as i64 + down.len().saturating_sub(1) as i64 * interval as i64);
        let skip = down.len().saturating_sub(1 + 3600 / interval as usize);
        let mut new_samples = Vec::with_capacity(down.len() - skip);
        for (i, value) in down.iter().enumerate().skip(skip) {
            new_samples.push((sample(value), up.map_or(f64::NAN, |v| sample(&v[i]))));
        }

        let old_interval = self.interval;
        let old_end = self.end;
        let old_total = self.carry.len() + self.samples.len();

        let next_scroll = if !new_samples.is_empty()
            && !self.samples.is_empty()
            && old_interval == new_interval
            && let (Some(prev), Some(next)) = (old_end, new_end)
        {
            if next == prev {
                if reduced_motion { None } else { self.scroll }
            } else if next > prev {
                let delta_slots = (next - prev) as f64 / interval as f64;
                let slots = (self.seconds / new_interval) as usize;
                if !reduced_motion && slots > 0 && delta_slots <= MAX_SCROLL_SLOTS as f64 {
                    let remaining = self.scroll_offset_at(now, false);
                    let from = (remaining + delta_slots)
                        .min(MAX_SCROLL_SLOTS as f64)
                        .min(slots as f64);
                    (from > 0.).then_some(Scroll {
                        from,
                        start: now,
                        duration: SCROLL_DURATION,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let mut next_carry = Vec::new();
        if next_scroll.is_some()
            && old_interval == new_interval
            && old_total > 0
            && !new_samples.is_empty()
            && let (Some(prev_end), Some(next_end)) = (old_end, new_end)
        {
            let step = interval as i64;
            let old_first = prev_end - (old_total - 1) as i64 * step;
            let new_first = next_end - (new_samples.len() - 1) as i64 * step;
            if new_first > old_first && (new_first - old_first) % step == 0 {
                let older = ((new_first - old_first) / step) as usize;
                if older <= old_total {
                    let start_idx = older.saturating_sub(MAX_SCROLL_SLOTS);
                    next_carry.extend(
                        self.carry
                            .iter()
                            .chain(self.samples.iter())
                            .skip(start_idx)
                            .take(older - start_idx)
                            .copied(),
                    );
                }
            }
        }

        self.interval = new_interval;
        self.received = now;
        self.end = new_end;
        self.samples = new_samples;
        self.carry = next_carry;
        self.scroll = next_scroll;
        true
    }

    fn visible(&self) -> &[(f64, f64)] {
        let count = 1 + (self.seconds / self.interval) as usize;
        &self.samples[self.samples.len().saturating_sub(count)..]
    }

    fn series_for(&self, offset: f64) -> (usize, usize, Vec<(f64, f64)>) {
        let slots = self.slots();
        let extra = if slots == 0 || offset <= 0. {
            0
        } else {
            offset.ceil() as usize
        };
        let len = slots + extra + 1;
        let carry_len = if extra > 0 { self.carry.len() } else { 0 };
        let avail = carry_len + self.samples.len();
        let take = avail.min(len);
        let skip = avail - take;
        let mut series = Vec::with_capacity(len);
        series.resize(len - take, (f64::NAN, f64::NAN));
        let raw = self.carry[..carry_len]
            .iter()
            .chain(self.samples.iter())
            .skip(skip);
        series.extend(raw.map(|&(down, up)| {
            let shown = self.live_upload.is_some() && down.is_finite();
            (down, if shown { up } else { f64::NAN })
        }));
        (slots, extra, series)
    }

    pub(super) fn pointer(&mut self, x: f32, y: f32) -> bool {
        let before = self.pointer;
        self.pointer = (self.plot.w > 0.
            && x >= self.plot.x
            && x <= self.plot.right()
            && y >= self.plot.y
            && y <= self.plot.bottom())
        .then_some((x, y));
        before != self.pointer
    }

    fn tooltip(&self, age: usize, (down, up): (f64, f64)) -> String {
        let seconds = age * self.interval as usize;
        let mut tip = if !down.is_finite() {
            "No figure".to_owned()
        } else if self.live_upload.is_some() && up.is_finite() {
            format!("↓ {}   ↑ {}", label(down), label(up))
        } else {
            label(down)
        };
        if let Some(clock) = self.end.and_then(|end| local_clock(end - seconds as i64)) {
            tip.push_str(&format!(" · {clock}"));
        }
        format!("{tip} · {}", ago(seconds))
    }

    pub(super) fn draw(
        &mut self,
        p: &mut Painter<'_>,
        area: Rect,
        dark: bool,
        collapsed: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) -> Rect {
        self.draw_at(
            p,
            area,
            dark,
            collapsed,
            hit,
            Instant::now(),
            mdshared_ui::platform::motion_reduced(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_at(
        &mut self,
        p: &mut Painter<'_>,
        area: Rect,
        dark: bool,
        collapsed: bool,
        hit: &mut dyn FnMut(Rect, &str),
        now: Instant,
        reduced_motion: bool,
    ) -> Rect {
        self.skipped_plot = false;
        let Some((narrow, rows, header)) = Self::header_layout(area) else {
            self.plot = Rect::default();
            self.pointer = None;
            self.cancel_scroll();
            return area;
        };
        let height = Self::panel_height(area, collapsed);
        let panel = Rect::new(area.x, area.bottom() - height, area.w, height);
        let clip = p.clip(panel);
        let bg = if dark { [32; 3] } else { [243; 3] };
        let text = if dark { [230; 3] } else { [27; 3] };
        let edge = if dark { [56; 3] } else { [220; 3] };
        let accent = if dark { [74, 163, 240] } else { [31, 111, 197] };
        let orange = if dark { [240, 163, 94] } else { [179, 92, 0] };
        p.fill(panel, bg);
        p.fill(Rect::new(panel.x, panel.y, panel.w, p.px()), edge);
        let toggle = Rect::new(panel.x + 3., panel.y + 5., 24., 22.);
        p.rbox(toggle, 4., edge);
        p.text_center(Ui, 12., toggle, if collapsed { "▲" } else { "▼" }, text);
        hit(toggle, "graph:summary");
        for (i, (seconds, caption)) in PERIODS.into_iter().enumerate() {
            let r = Rect::new(
                panel.right() - 208. + 50. * i as f32,
                panel.y + 5.,
                48.,
                22.,
            );
            let active = seconds == self.seconds;
            if active {
                p.rbox(r, 4., edge);
            }
            p.text_center(Ui, 11., r, caption, if active { accent } else { text });
            hit(r, &format!("graph:{seconds}"));
        }

        let remaining = Rect::new(area.x, area.y, area.w, area.h - height);
        let [current, average, peak, up] = summary(self.visible());
        let upload = self.upload_figure(up);
        let figures = if upload.is_some() { 4 } else { 3 };
        let columns = if rows == 3. { 2 } else { figures };
        let w = (panel.w - if narrow { 12. } else { 246. }) / columns as f32;
        for (i, (name, value, color)) in [
            ("↓ Now", current, accent),
            ("Average", average, text),
            ("Peak", peak, text),
            ("↑ Now", upload.unwrap_or(f64::NAN), orange),
        ]
        .into_iter()
        .take(figures)
        .enumerate()
        {
            let x = panel.x + if narrow { 6. } else { 32. } + (i % columns) as f32 * w;
            let y = panel.y + 5. + if narrow { 24. } else { 0. } + (i / columns) as f32 * 24.;
            p.text_center(
                Ui,
                11.,
                Rect::new(x, y, w, 22.),
                &format!("{name} {}", label(value)),
                color,
            );
        }
        if collapsed {
            self.plot = Rect::default();
            self.pointer = None;
            self.cancel_scroll();
            p.restore(clip);
            return remaining;
        }
        let chart = Rect::new(
            panel.x + 10.,
            panel.y + header,
            panel.w - 20.,
            height - header - 5.,
        );
        // Inspector damage can overlap the header without reaching the
        // wave. Keep its final frame pending until we paint the chart.
        if clip.3 <= (chart.y * p.scale).round() as i32 + p.origin().1
            || clip.1 >= (chart.bottom() * p.scale).round() as i32 + p.origin().1
        {
            self.skipped_plot = true;
            p.restore(clip);
            return remaining;
        }
        let offset = self.scroll_offset_at(now, reduced_motion);
        if offset == 0. {
            self.cancel_scroll();
        }
        let (slots, extra, series) = self.series_for(offset);
        let top = self
            .scale
            .update(&series, now.saturating_duration_since(self.epoch));
        let top_label = label(top);
        let margin = p.measure(Ui, 10., &top_label) + 8.;
        let muted = if dark { [163; 3] } else { [92; 3] };
        let chart_clip = p.clip(chart);
        let has_axes = chart.w >= 180. && chart.h >= 48. && margin < chart.w / 2.;
        self.plot = if has_axes {
            Rect::new(
                chart.x + margin,
                chart.y + 6.,
                chart.w - margin,
                chart.h - 21.,
            )
        } else {
            chart
        };
        if let Some((x, y)) = self.pointer {
            self.pointer(x, y);
        }
        let plot = self.plot;
        self.plot_pixels = f64::from(plot.w * p.scale);
        if has_axes {
            for (y, caption) in [(plot.y, top_label.as_str()), (plot.bottom(), "0")] {
                p.text_center(
                    Ui,
                    10.,
                    Rect::new(chart.x, y - 6., margin - 6., 12.),
                    caption,
                    muted,
                );
            }
            if slots > 0 {
                let left = axis_age((slots as u64).saturating_mul(self.interval as u64));
                p.text_center(
                    Ui,
                    10.,
                    Rect::new(plot.x - 32., plot.bottom() + 2., 64., 13.),
                    &left,
                    muted,
                );
            }
            p.text_center(
                Ui,
                10.,
                Rect::new(plot.right() - 26., plot.bottom() + 2., 26., 13.),
                "Now",
                muted,
            );
        }
        for y in [plot.y, plot.cy(), plot.bottom() - p.px()] {
            for i in 0..(plot.w / 7.).ceil() as usize {
                p.fill(Rect::new(plot.x + i as f32 * 7., y, 4., p.px()), edge);
            }
        }
        let x_at = |i: usize| {
            if slots == 0 {
                plot.right()
            } else {
                plot.x + plot.w * ((i as f64 - extra as f64 + offset) / slots as f64) as f32
            }
        };
        let inset = (plot.h / 2.).min(1.);
        let y_at =
            |v: f64| plot.bottom() - inset - (positive(v) / top) as f32 * (plot.h - 2. * inset);
        let dot = |p: &mut Painter<'_>, x: f32, v: f64, color: Rgb| {
            p.rbox(Rect::new(x - 2.5, y_at(v) - 2.5, 5., 5.), 2.5, color);
        };
        let wave_top = (plot.y - 3.).max(chart.y);
        let wave_bottom = (plot.bottom() + 3.).min(chart.bottom());
        let wave_clip = p.clip(Rect::new(
            plot.x,
            wave_top,
            plot.w,
            (wave_bottom - wave_top).max(0.),
        ));
        // Keep coincident idle lines blue even after a positive upload sample.
        for upload in [true, false] {
            if upload && self.live_upload.is_none() {
                continue;
            }
            let color = if upload { orange } else { accent };
            let mut path = Path::new();
            let mut previous = None;
            let mut has_line = false;
            for (i, &(d, u)) in series.iter().enumerate() {
                let value = if upload { u } else { d };
                // Unknown intervals are gaps, not samples at zero. Start a new
                // path after each gap and retain isolated measurements as dots.
                if !value.is_finite() {
                    previous = None;
                    continue;
                }
                // Consecutive samples have equal horizontal spacing. Keep
                // endpoints, turns and gaps; omit only straight-line joins.
                if i > 0 && i + 1 < series.len() {
                    let sample = |(down, up): (f64, f64)| if upload { up } else { down };
                    let a = sample(series[i - 1]);
                    let b = sample(series[i + 1]);
                    if a.is_finite()
                        && b.is_finite()
                        && positive(value) - positive(a) == positive(b) - positive(value)
                    {
                        continue;
                    }
                }
                let x = x_at(i);
                let next_finite = series
                    .get(i + 1)
                    .is_some_and(|&(nd, nu)| (if upload { nu } else { nd }).is_finite());
                if previous.is_none() && !next_finite {
                    dot(p, x, value, color);
                }
                path = if previous.is_none() {
                    path.move_to(x, y_at(value))
                } else {
                    has_line = true;
                    path.line_to(x, y_at(value))
                };
                previous = Some(i);
            }
            if has_line {
                p.stroke_path(&path, if upload { 1.6 } else { 2.0 }, color, 1.0);
            }
        }
        p.restore(wave_clip);
        p.restore(chart_clip);
        let hover = self.pointer.map(|(px, _)| {
            let age = hover_age(plot, slots, offset, px);
            let idx = (slots + extra).saturating_sub(age);
            (age, idx, series[idx])
        });
        if self.samples.is_empty() {
            p.text_center(Ui, 12., plot, "No speed history", text);
        } else if let Some((age, idx, (down, up))) = hover {
            let tip = self.tooltip(age, (down, up));
            let x = x_at(idx).clamp(plot.x, (plot.right() - p.px()).max(plot.x));
            p.fill(Rect::new(x, plot.y, p.px(), plot.h), text);
            for (v, color) in [(up, orange), (down, accent)] {
                if v.is_finite() {
                    dot(p, x, v, color);
                }
            }
            let width = (p.measure(Ui, 11., &tip) + 14.).min(chart.w);
            let left = (x - width / 2.).clamp(chart.x, (chart.right() - width).max(chart.x));
            let r = Rect::new(left, chart.y, width, 22.);
            p.frame(r, 4., bg, edge);
            p.text_center(Ui, 11., r, &tip, text);
        }
        p.restore(clip);
        remaining
    }
}

#[cfg(test)]
#[path = "graph_render_tests.rs"]
mod graph_render_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_open_reuses_the_host_hour_across_periods_and_hovers_the_same_second() {
        let mut graph = Graph::default();
        let mut down = vec![0; 3600];
        let mut up = vec![0; 3600];
        for (age, rate) in [(3599, 800), (1800, 400), (300, 200), (60, 100), (0, 20)] {
            down[3599 - age] = rate;
        }
        up[3539] = 42;
        let now = Instant::now();
        assert!(graph.reply_at(
            "speed.historyResult",
            &json!({"jobId":null, "start":"2026-12-15T12:00:01+00:00",
                    "intervalSeconds":1, "bytesPerSecond":down, "uploadBytesPerSecond":up}),
            now,
            false,
        ));
        graph.sync_upload(
            &[json!({"state":"completed","torrent":{"seeding":true,"uploadRate":99}})],
            graph.host_now(),
        );
        let clock = local_clock(list::timestamp("2026-12-15T12:59:00Z").unwrap() as i64).unwrap();
        let plot = Rect::new(10., 20., 600., 80.);
        for (period, mean, peak) in [
            (60, 120. / 61., 100.),
            (300, 320. / 301., 200.),
            (1800, 720. / 1801., 400.),
            (3600, 1520. / 3600., 800.),
        ] {
            assert!(graph.action(&format!("graph:{period}")));
            assert_eq!(summary(graph.visible()), [20., mean, peak, 0.]);
            assert_eq!(graph.upload_figure(summary(graph.visible())[3]), Some(0.));
            let (slots, _, series) = graph.series_for(0.);
            let x = plot.right() - plot.w * 60. / period as f32;
            let age = hover_age(plot, slots, 0., x);
            assert_eq!(
                graph.tooltip(age, series[slots - age]),
                format!("↓ 100 B/s   ↑ 42 B/s · {clock} · 1 min 00 s ago")
            );
            assert!(graph.next_frame_at(now, false).is_none());
        }
    }

    #[test]
    fn backfill_uses_host_interval_and_hover_wraps_at_midnight() {
        let mut graph = Graph::default();
        assert_eq!(graph.request(), ("speed.history", json!({})));
        assert!(graph.reply(
            "speed.historyResult",
            &json!({
                "start":"2026-12-15T02:59:00+03:00", "intervalSeconds":30,
                "bytesPerSecond":[900,0,60,30], "uploadBytesPerSecond":[0,0,5,12]
            })
        ));
        let midnight = list::timestamp("2026-12-15T00:00:00Z").unwrap() as i64;
        assert_eq!(graph.end, Some(midnight + 30));
        let clock = local_clock(midnight - 30).unwrap();
        #[cfg(windows)]
        assert_eq!(clock.len(), 8);
        assert_eq!(
            graph.tooltip(2, (0., 0.)),
            format!("0 B/s · {clock} · 1 min 00 s ago")
        );
        assert!(graph.action("graph:60"));
        assert_eq!(summary(graph.visible()), [30., 30., 60., 12.]);
        assert!(!graph.action("graph:90"));
        assert_eq!(graph.visible().len(), 3);
        for id in ["graph:300", "graph:1800", "graph:3600"] {
            assert!(graph.action(id));
            assert_eq!(summary(graph.visible())[2], 900.);
        }
    }

    #[test]
    fn only_running_torrents_contribute_and_live_rates_never_fill_history() {
        let mut graph = Graph::default();
        let jobs = [
            json!({"state":"downloading"}),
            json!({"state":"paused","torrent":{"seeding":true,"uploadRate":200}}),
            json!({"state":"completed","torrent":{"seeding":true,"uploadRate":7}}),
            json!({"state":"retryWaiting","updatedAt":"1970-01-01T00:00:00Z",
                   "torrent":{"uploadRate":5}}),
        ];
        graph.sync_upload(&jobs, 10.);
        assert_eq!(graph.upload_figure(f64::NAN), Some(12.));
        assert_eq!(graph.upload_figure(0.), Some(0.));
        graph.sync_upload(&jobs, 11.);
        assert_eq!(graph.upload_figure(f64::NAN), Some(7.));
        assert_eq!(graph.tooltip(0, (3., f64::NAN)), "3 B/s · now");
        assert_eq!(graph.tooltip(2, (3., 4.)), "↓ 3 B/s   ↑ 4 B/s · 2 s ago");
        graph.sync_upload(&jobs[..2], 11.);
        assert_eq!(graph.upload_figure(4.), None);
        assert_eq!(graph.tooltip(2, (3., 4.)), "3 B/s · 2 s ago");
    }

    #[test]
    fn hover_identifies_missing_history_without_inventing_a_clock_or_idle_rate() {
        let mut graph = Graph::default();
        graph.sync_upload(&[json!({"state":"downloading","torrent":{}})], 0.);
        assert_eq!(graph.upload_figure(f64::NAN), Some(0.));
        assert_eq!(
            graph.tooltip(3600, (f64::NAN, f64::NAN)),
            "No figure · 1 h 00 min ago"
        );
        assert_eq!(
            graph.tooltip(65, (f64::NAN, 4.)),
            "No figure · 1 min 05 s ago"
        );
    }

    #[test]
    fn gaps_are_not_idle_seconds_and_job_replies_cannot_replace_totals() {
        let mut graph = Graph::default();
        graph.reply(
            "speed.historyResult",
            &json!({
                "bytesPerSecond":[0,-1,100,null], "uploadBytesPerSecond":[123]
            }),
        );
        assert!(!graph.reply(
            "speed.historyResult",
            &json!({"jobId":"a","bytesPerSecond":[5]})
        ));
        assert!(!graph.reply(
            "speed.historyResult",
            &json!({"intervalSeconds":0,"bytesPerSecond":[]})
        ));
        let [current, average, peak, upload] = summary(graph.visible());
        assert!(current.is_nan() && upload.is_nan());
        assert_eq!((average, peak), (50., 100.));
        graph.plot = Rect::new(10., 20., 100., 40.);
        assert!(!graph.pointer(20., 10.));
        assert!(graph.pointer(110., 40.));
        assert!(graph.pointer(111., 40.));
        assert!(graph.pointer.is_none());
    }

    #[test]
    fn panel_height_matches_layout_breakpoints_and_returns_zero_when_too_small() {
        assert_eq!(
            Graph::panel_height(Rect::new(0., 0., 239., 300.), false),
            0.
        );
        assert_eq!(
            Graph::panel_height(Rect::new(0., 0., 800., 155.), false),
            0.
        );
        assert_eq!(Graph::panel_height(Rect::new(0., 0., 800., 155.), true), 0.);
        // Wide (>= 720): 1 row -> header = 32, expanded = 128
        assert_eq!(
            Graph::panel_height(Rect::new(0., 0., 800., 300.), true),
            32.
        );
        assert_eq!(
            Graph::panel_height(Rect::new(0., 0., 800., 300.), false),
            128.
        );
        // Medium (480..720): 2 rows -> header = 56, expanded = 152 (capped at area.h - 32)
        assert_eq!(
            Graph::panel_height(Rect::new(0., 0., 600., 300.), true),
            56.
        );
        assert_eq!(
            Graph::panel_height(Rect::new(0., 0., 600., 300.), false),
            152.
        );
        assert_eq!(
            Graph::panel_height(Rect::new(0., 0., 600., 160.), false),
            128.
        );
        // Narrow (240..480): 3 rows -> header = 80, min expanded = 134
        assert_eq!(
            Graph::panel_height(Rect::new(0., 0., 320., 300.), true),
            80.
        );
        assert_eq!(
            Graph::panel_height(Rect::new(0., 0., 320., 160.), false),
            134.
        );
    }

    #[test]
    fn scroll_cadence_tracks_device_distance_and_always_lands_on_the_deadline() {
        let start = Instant::now();
        let mut graph = Graph::default();
        graph.samples.push((1., 0.));
        graph.scroll = Some(Scroll {
            from: 1.,
            start,
            duration: SCROLL_DURATION,
        });
        graph.plot_pixels = 1800.;
        assert_eq!(
            graph.next_frame_at(start, false),
            Some(start + Duration::from_millis(500))
        );
        graph.plot_pixels = 2700.;
        assert_eq!(
            graph.next_frame_at(start + Duration::from_millis(200), false),
            Some(start + Duration::from_millis(500))
        );
        graph.plot_pixels = 3600.;
        assert_eq!(
            graph.next_frame_at(start, false),
            Some(start + SCROLL_DURATION / 3)
        );
        assert_eq!(
            graph.next_frame_at(start + Duration::from_millis(890), false),
            Some(start + SCROLL_DURATION)
        );
        graph.seconds = 60;
        for ms in 1..16 {
            assert_eq!(
                graph.next_frame_at(start + Duration::from_millis(ms), false),
                Some(start + FRAME_INTERVAL)
            );
        }
        assert_eq!(
            graph.next_frame_at(start, false),
            Some(start + FRAME_INTERVAL)
        );
        assert!(graph.next_frame_at(start, true).is_none());
    }

    #[test]
    fn smooth_scroll_tracks_monotonic_time_handles_early_and_large_jumps_and_reduced_motion() {
        let mut graph = Graph::default();
        assert!(graph.action("graph:60"));
        let t0 = Instant::now();
        assert!(graph.next_frame_at(t0, false).is_none());

        // First reply never scrolls.
        assert!(graph.reply_at(
            "speed.historyResult",
            &json!({"start":"2026-12-15T12:00:00Z","intervalSeconds":1,"bytesPerSecond":[100,200,300]}),
            t0,
            false,
        ));
        assert_eq!(graph.scroll_offset_at(t0, false), 0.);
        assert!(graph.next_frame_at(t0, false).is_none());

        // Advancing by 1s arms a 1-slot scroll over 1s.
        let t1 = t0 + Duration::from_secs(1);
        assert!(graph.reply_at(
            "speed.historyResult",
            &json!({"start":"2026-12-15T12:00:00Z","intervalSeconds":1,"bytesPerSecond":[100,200,300,400]}),
            t1,
            false,
        ));
        assert!((graph.scroll_offset_at(t1, false) - 1.0).abs() < 1e-6);
        assert!(
            (graph.scroll_offset_at(t1 + Duration::from_millis(500), false) - 0.5).abs() < 1e-6
        );
        assert_eq!(
            graph.next_frame_at(t1 + Duration::from_millis(500), false),
            Some(t1 + Duration::from_millis(512))
        );
        // Near completion clamps deadline to exact end; reduced motion suppresses all motion.
        assert_eq!(
            graph.next_frame_at(t1 + Duration::from_millis(995), false),
            Some(t1 + Duration::from_secs(1))
        );
        assert_eq!(
            graph.scroll_offset_at(t1 + Duration::from_millis(500), true),
            0.
        );
        assert!(
            graph
                .next_frame_at(t1 + Duration::from_millis(500), true)
                .is_none()
        );

        // Early reply at +800ms carries remaining 0.2 slot smoothly into 1.2 slots.
        let t2 = t1 + Duration::from_millis(800);
        assert!(graph.reply_at(
            "speed.historyResult",
            &json!({"start":"2026-12-15T12:00:00Z","intervalSeconds":1,"bytesPerSecond":[100,200,300,400,500]}),
            t2,
            false,
        ));
        assert!((graph.scroll_offset_at(t2, false) - 1.2).abs() < 1e-6);

        // Same-timestamp reply keeps existing scroll running untouched.
        let t2b = t2 + Duration::from_millis(250);
        assert!(graph.reply_at(
            "speed.historyResult",
            &json!({"start":"2026-12-15T12:00:00Z","intervalSeconds":1,"bytesPerSecond":[100,200,300,400,550]}),
            t2b,
            false,
        ));
        assert!((graph.scroll_offset_at(t2b, false) - 0.9).abs() < 1e-6);

        // Large jump (> MAX_SCROLL_SLOTS, e.g. post-minimize backfill) snaps cleanly.
        let t3 = t2 + Duration::from_secs(10);
        assert!(graph.reply_at(
            "speed.historyResult",
            &json!({"start":"2026-12-15T12:00:10Z","intervalSeconds":1,"bytesPerSecond":[100,200,300,400,500]}),
            t3,
            false,
        ));
        assert_eq!(graph.scroll_offset_at(t3, false), 0.);
        assert!(graph.next_frame_at(t3, false).is_none());

        // Switching period cancels any active scroll.
        let t4 = t3 + Duration::from_secs(1);
        assert!(graph.reply_at(
            "speed.historyResult",
            &json!({"start":"2026-12-15T12:00:11Z","intervalSeconds":1,"bytesPerSecond":[100,200,300,400,500]}),
            t4,
            false,
        ));
        assert!(graph.next_frame_at(t4, false).is_some());
        assert!(graph.action("graph:300"));
        assert_eq!(graph.scroll_offset_at(t4, false), 0.);
        assert!(graph.next_frame_at(t4, false).is_none());
    }

    #[test]
    fn hover_age_maps_shifted_samples_and_clamps_to_on_screen_range() {
        let plot = Rect::new(50., 10., 600., 80.);
        // 6 slots -> 100 px per slot. At offset 0.5, ages 1..=6 lie at x = 600, 500, ..., 100.
        assert_eq!(hover_age(plot, 6, 0.5, 400.), 3);
        assert_eq!(hover_age(plot, 6, 0.5, 600.), 1);
        assert_eq!(hover_age(plot, 6, 0.5, 650.), 1); // right edge stays on-screen (not age 0)
        assert_eq!(hover_age(plot, 6, 0.5, 50.), 6); // left edge stays on-screen (not age 7)
        // At offset 1.0, ages 1..=7 map directly to x = 650..=50 (continuous with pre-arrival frame).
        assert_eq!(hover_age(plot, 6, 1.0, 650.), 1);
        assert_eq!(hover_age(plot, 6, 1.0, 50.), 7);
        // At rest (offset 0.0), ages 0..=6 map to x = 650..=50.
        assert_eq!(hover_age(plot, 6, 0.0, 650.), 0);
        assert_eq!(hover_age(plot, 6, 0.0, 50.), 6);
    }

    #[test]
    fn full_hour_carry_preserves_exiting_sample_without_altering_summary() {
        let mut graph = Graph::default();
        assert!(graph.action("graph:3600"));
        let t0 = Instant::now();
        let first: Vec<u64> = (1..=3600).collect();
        assert!(graph.reply_at(
            "speed.historyResult",
            &json!({"start":"2026-12-15T12:00:01Z","intervalSeconds":1,"bytesPerSecond":first}),
            t0,
            false,
        ));
        let second: Vec<u64> = (2..=3601).collect();
        let t1 = t0 + Duration::from_secs(1);
        assert!(graph.reply_at(
            "speed.historyResult",
            &json!({"start":"2026-12-15T12:00:02Z","intervalSeconds":1,"bytesPerSecond":second}),
            t1,
            false,
        ));
        assert_eq!(graph.carry.len(), 1);
        assert_eq!(graph.carry[0].0, 1.);
        // Summary uses only the latest visible window, never carried-over samples.
        let [current, _, peak, _] = summary(graph.visible());
        assert_eq!((current, peak), (3601., 3601.));
        let (slots, extra, series) = graph.series_for(0.5);
        assert_eq!((slots, extra, series.len()), (3600, 1, 3602));
        assert!(series[0].0.is_nan());
        assert_eq!(series[1].0, 1.); // carried exiting sample at age = 3600
        assert_eq!(series[3601].0, 3601.); // incoming sample at age = 0
    }
}
impl super::Desktop {
    pub(super) fn refresh_history(&mut self) {
        if self.online
            && self.client.is_some()
            && !self
                .pending
                .values()
                .any(|(k, j)| k == "speed.history" && j.is_none())
        {
            let (kind, body) = self.chart.request();
            self.graph_refresh = false;
            self.send(kind, body, false);
        }
    }
}

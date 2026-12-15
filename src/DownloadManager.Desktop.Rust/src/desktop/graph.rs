//! Aggregate history. The shell owns expansion; call `draw` only when expanded.
//! Request on connect, expand and once per active second (including the final
//! stop). No idle timer: the Host backfills silent seconds on the next read.
use crate::{charts, list};
use mdshared_ui::gfx::{Face::Ui, Painter, Rect};
use serde_json::{Value, json};
use std::time::Instant;

const PERIODS: [(u32, &str); 4] = [
    (60, "1 min"),
    (300, "5 min"),
    (1800, "30 min"),
    (3600, "1 h"),
];

pub(super) struct Graph {
    seconds: u32,
    interval: u32,
    end: Option<i64>,
    samples: Vec<(f64, f64)>,
    scale: charts::SpeedScale,
    epoch: Instant,
    pointer: Option<(f32, f32)>,
    plot: Rect,
}

impl Default for Graph {
    fn default() -> Self {
        Self {
            seconds: 1800,
            interval: 1,
            end: None,
            samples: Vec::new(),
            scale: Default::default(),
            epoch: Instant::now(),
            pointer: None,
            plot: Rect::default(),
        }
    }
}

fn sample(value: &Value) -> f64 {
    value.as_u64().map_or(f64::NAN, |n| n as f64)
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
        }
        true
    }

    pub(super) fn reply(&mut self, kind: &str, body: &Value) -> bool {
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
        self.interval = interval as u32;
        self.end = body["start"]
            .as_str()
            .and_then(list::timestamp)
            .filter(|t| t.is_finite() && t.abs() < 1e12)
            .map(|t| t.floor() as i64 + down.len().saturating_sub(1) as i64 * interval as i64);
        self.samples.clear();
        let skip = down.len().saturating_sub(1 + 3600 / interval as usize);
        for (i, value) in down.iter().enumerate().skip(skip) {
            self.samples
                .push((sample(value), up.map_or(f64::NAN, |v| sample(&v[i]))));
        }
        true
    }

    fn visible(&self) -> &[(f64, f64)] {
        let count = 1 + (self.seconds / self.interval) as usize;
        &self.samples[self.samples.len().saturating_sub(count)..]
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

    fn time(&self, age: usize) -> Option<String> {
        let t = (self.end? - age as i64 * i64::from(self.interval)).rem_euclid(86400);
        Some(format!(
            "{:02}:{:02}:{:02} UTC",
            t / 3600,
            t / 60 % 60,
            t % 60
        ))
    }

    pub(super) fn draw(
        &mut self,
        p: &mut Painter<'_>,
        area: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) -> Rect {
        self.plot = Rect::default();
        if area.w < 240. || area.h < 156. {
            self.pointer = None;
            return area;
        }
        let narrow = area.w < 720.;
        let rows = if area.w < 480. {
            3.
        } else if narrow {
            2.
        } else {
            1.
        };
        let header: f32 = 8. + rows * 24.;
        let height = (header + 96.).min(area.h - 32.).max(header + 54.);
        let panel = Rect::new(area.x, area.bottom() - height, area.w, height);
        let clip = p.clip(panel);
        let bg = if dark { [32; 3] } else { [243; 3] };
        let text = if dark { [230; 3] } else { [27; 3] };
        let edge = if dark { [56; 3] } else { [220; 3] };
        let accent = if dark { [74, 163, 240] } else { [31, 111, 197] };
        let orange = if dark { [240, 163, 94] } else { [179, 92, 0] };
        p.fill(panel, bg);
        p.fill(Rect::new(panel.x, panel.y, panel.w, p.px()), edge);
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

        let chart = Rect::new(
            panel.x + 10.,
            panel.y + header,
            panel.w - 20.,
            height - header - 5.,
        );
        let count = self.visible().len();
        let values = &self.samples[self.samples.len() - count..];
        let top = self.scale.update(values, self.epoch.elapsed());
        let margin = p.measure(Ui, 10., &label(top)) + 8.;
        self.plot = Rect::new(
            chart.x + margin,
            chart.y + 6.,
            chart.w - margin,
            chart.h - 21.,
        );
        if let Some((x, y)) = self.pointer {
            self.pointer(x, y);
        }
        let slots = (self.seconds / self.interval) as usize;
        let age = self.pointer.map(|(x, _)| {
            let ratio = (x - self.plot.x) / self.plot.w;
            slots.saturating_sub((f64::from(ratio) * slots as f64).round() as usize)
        });
        let values = self.visible();
        let [now, average, peak, up] = summary(values);
        let columns = if rows == 3. { 2 } else { 4 };
        let w = (panel.w - if narrow { 12. } else { 220. }) / columns as f32;
        for (i, (name, value, color)) in [
            ("↓ Now", now, accent),
            ("Average", average, text),
            ("Peak", peak, text),
            ("↑ Now", up, orange),
        ]
        .into_iter()
        .enumerate()
        {
            let x = panel.x + 6. + (i % columns) as f32 * w;
            let y = panel.y + 5. + if narrow { 24. } else { 0. } + (i / columns) as f32 * 24.;
            p.text_center(
                Ui,
                11.,
                Rect::new(x, y, w, 22.),
                &format!("{name} {}", label(value)),
                color,
            );
        }

        // Keep a newly started Host at the right of the selected period.
        // Unknown seconds never enter the averages or the hover readout.
        let missing = slots + 1 - count;
        let mut padded = Vec::new();
        let series = if missing > 0 {
            padded.resize(missing, (f64::NAN, f64::NAN));
            padded.extend_from_slice(values);
            &padded[..]
        } else {
            values
        };
        charts::speed_history(p, chart, series, self.interval, top, None, false, dark);
        let plot = self.plot;
        let x_at = |i: usize| {
            if slots == 0 {
                plot.right()
            } else {
                plot.x + plot.w * i as f32 / slots as f32
            }
        };
        // The shared chart draws non-finite rates at zero. Erase unknown
        // stretches, including the connecting strokes at either boundary.
        let mut i = 0;
        while i < series.len() {
            if series[i].0.is_finite() {
                i += 1;
                continue;
            }
            let left = x_at(i.saturating_sub(1));
            while i < series.len() && !series[i].0.is_finite() {
                i += 1;
            }
            let right = x_at(i.min(slots));
            p.fill(Rect::new(left, plot.y, right - left, plot.h), bg);
        }
        let mark = |p: &mut Painter<'_>, x: f32, (down, up): (f64, f64)| {
            for (v, color) in [(down, accent), (up, orange)] {
                if v.is_finite() {
                    let y = plot.bottom() - 1. - (v / top) as f32 * (plot.h - 2.);
                    p.rbox(Rect::new(x - 2.5, y - 2.5, 5., 5.), 2.5, color);
                }
            }
        };
        if count == 1 {
            mark(p, plot.right(), values[0]);
        }
        if count == 0 {
            p.text_center(Ui, 12., plot, "No speed history", text);
        } else if let Some(age) = age.filter(|&age| age < count) {
            let (down, up) = series[slots - age];
            let time = self
                .time(age)
                .unwrap_or_else(|| format!("−{} s", age * self.interval as usize));
            let tip = format!("{time}   ↓ {}   ↑ {}", label(down), label(up));
            let x = x_at(slots - age).min(plot.right() - p.px());
            p.fill(Rect::new(x, plot.y, p.px(), plot.h), text);
            mark(p, x, (down, up));
            let width = (p.measure(Ui, 11., &tip) + 14.).min(chart.w);
            let left = (x - width / 2.).clamp(chart.x, (chart.right() - width).max(chart.x));
            let r = Rect::new(left, chart.y, width, 22.);
            p.frame(r, 4., bg, edge);
            p.text_center(Ui, 11., r, &tip, text);
        }
        p.restore(clip);
        Rect::new(area.x, area.y, area.w, area.h - height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(graph.time(0).as_deref(), Some("00:00:30 UTC"));
        assert_eq!(graph.time(2).as_deref(), Some("23:59:30 UTC"));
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

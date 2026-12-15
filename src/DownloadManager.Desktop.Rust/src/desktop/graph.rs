//! Aggregate history. The shell owns expansion and the collapsed summary.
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
    received: Instant,
    samples: Vec<(f64, f64)>,
    live_upload: Option<f64>,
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
            received: Instant::now(),
            samples: Vec::new(),
            live_upload: None,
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

    pub(super) fn host_now(&self) -> f64 {
        self.end.map_or_else(list::now, |end| {
            end as f64 + self.received.elapsed().as_secs_f64()
        })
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
        self.received = Instant::now();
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
        let height = if collapsed {
            header
        } else {
            (header + 96.).min(area.h - 32.).max(header + 54.)
        };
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

        let [now, average, peak, up] = summary(self.visible());
        let upload = self.upload_figure(up);
        let figures = if upload.is_some() { 4 } else { 3 };
        let columns = if rows == 3. { 2 } else { figures };
        let w = (panel.w - if narrow { 12. } else { 246. }) / columns as f32;
        for (i, (name, value, color)) in [
            ("↓ Now", now, accent),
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
        let remaining = Rect::new(area.x, area.y, area.w, area.h - height);
        if collapsed {
            self.pointer = None;
            p.restore(clip);
            return remaining;
        }
        let chart = Rect::new(
            panel.x + 10.,
            panel.y + header,
            panel.w - 20.,
            height - header - 5.,
        );
        let count = self.visible().len();
        let slots = (self.seconds / self.interval) as usize;
        let mut series = vec![(f64::NAN, f64::NAN); slots + 1 - count];
        series.extend(self.visible().iter().map(|&(down, up)| {
            let shown = self.live_upload.is_some() && down.is_finite();
            (down, if shown { up } else { f64::NAN })
        }));
        let top = self.scale.update(&series, self.epoch.elapsed());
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
        let age = self.pointer.map(|(x, _)| {
            let ratio = (x - self.plot.x) / self.plot.w;
            slots.saturating_sub((f64::from(ratio) * slots as f64).round() as usize)
        });
        let hover = age.map(|age| (age, series[slots - age]));
        let plot = self.plot;
        let x_at = |i: usize| {
            if slots == 0 {
                plot.right()
            } else {
                plot.x + plot.w * i as f32 / slots as f32
            }
        };
        // The shared chart suppresses all-zero upload series. For a running
        // torrent, recorded zeros are meaningful. Paint only measured runs,
        // underneath downloads so coincident idle lines stay blue as in WinUI.
        if self.live_upload.is_some() && !series.iter().any(|&(_, up)| up > 0.) {
            let y = plot.bottom() - 1.;
            let mut start = 0;
            for run in series.chunk_by(|a, b| a.1.is_finite() == b.1.is_finite()) {
                if run[0].1.is_finite() {
                    let x = x_at(start);
                    if run.len() == 1 {
                        p.rbox(Rect::new(x - 2.5, y - 2.5, 5., 5.), 2.5, orange);
                    } else {
                        let end = x_at(start + run.len() - 1);
                        p.fill(Rect::new(x, y - 1., end - x, 2.), orange);
                    }
                }
                start += run.len();
            }
        }
        charts::speed_history(p, chart, &series, self.interval, top, None, false, dark);
        let mark = |p: &mut Painter<'_>, x: f32, (down, up): (f64, f64)| {
            for (v, color) in [(up, orange), (down, accent)] {
                if v.is_finite() {
                    let y = plot.bottom() - 1. - (v / top) as f32 * (plot.h - 2.);
                    p.rbox(Rect::new(x - 2.5, y - 2.5, 5., 5.), 2.5, color);
                }
            }
        };
        if count == 0 {
            p.text_center(Ui, 12., plot, "No speed history", text);
        } else if let Some((age, (down, up))) = hover {
            let tip = self.tooltip(age, (down, up));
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

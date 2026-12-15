//! `cargo test --release --test window -- --ignored` (add `--frost` to request Mica).
//! Add `--foreground` to allow normal activation; Mica requires focus.
//! Custom harness: winit on Windows requires the process main thread.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    if args.iter().any(|a| a == "--list") {
        println!("window_500: test");
    } else if args.iter().any(|a| a == "--ignored") {
        window::run(
            args.iter().any(|a| a == "--frost"),
            args.iter().any(|a| a == "--foreground"),
        );
    } else {
        println!("window_500 ... ignored (opens a nonactivating test window)");
    }
}

#[cfg(windows)]
mod window {
    use inbound_desktop::{desktop::Desktop, ipc::Update};
    use mdshared_app::backdrop::Backdrop;
    use mdshared_ui::{
        gfx::{Painter, Rect},
        host::{self, Cx, Event, Presented},
        theme,
    };
    use serde_json::{Value, json};
    use std::{
        cell::Cell,
        rc::Rc,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{BOOL, FILETIME, HANDLE},
        System::Threading::{GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadTimes},
    };

    const PERIOD: Duration = Duration::from_millis(500);
    const TICKS: u32 = 10;
    const ROUNDS: u32 = 3;
    const MIB: u64 = 1024 * 1024;
    const TOTAL: u64 = 10 * 1024 * MIB;

    fn job(i: u32, tick: u32) -> Value {
        let active = i <= 5;
        let received = if active {
            TOTAL / 10 + 16 * MIB * u64::from(tick)
        } else {
            TOTAL
        };
        json!({
            "id": format!("00000000-0000-4000-8000-{i:012}"),
            "fileName": format!("dataset-{i:03}.tar.gz"),
            "url": format!("https://example.invalid/dataset-{i:03}.tar.gz"),
            "destinationDirectory": r"C:\Synthetic", "totalBytes": TOTAL,
            "receivedBytes": received, "progress": received as f64 / TOTAL as f64,
            "state": if active {"downloading"} else {"completed"},
            "bytesPerSecond": if active {32 * MIB} else {0},
            "canPause": active, "resumeSupported": true, "requestedConnections": 8,
            "activeConnections": if active {8} else {0}
        })
    }

    fn cpu(process: bool) -> Duration {
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: current pseudo-handles and four distinct writable FILETIMEs.
        let ok = unsafe {
            if process {
                GetProcessTimes(
                    GetCurrentProcess(),
                    &mut created,
                    &mut exited,
                    &mut kernel,
                    &mut user,
                )
            } else {
                GetThreadTimes(
                    GetCurrentThread(),
                    &mut created,
                    &mut exited,
                    &mut kernel,
                    &mut user,
                )
            }
        };
        assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
    }

    // windows-sys gates these two kernel32 calls behind Win32_System_WindowsProgramming.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryThreadCycleTime(thread: HANDLE, cycles: *mut u64) -> BOOL;
        fn QueryProcessCycleTime(process: HANDLE, cycles: *mut u64) -> BOOL;
    }

    fn cycles(process: bool) -> u64 {
        let mut value = 0;
        // SAFETY: current pseudo-handles and a writable 64-bit counter.
        let ok = unsafe {
            if process {
                QueryProcessCycleTime(GetCurrentProcess(), &mut value)
            } else {
                QueryThreadCycleTime(GetCurrentThread(), &mut value)
            }
        };
        assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
        value
    }

    fn time_text(time: Duration, active: bool) -> String {
        if active && time.is_zero() {
            "unavailable".into()
        } else {
            format!("{time:.3?}")
        }
    }

    #[derive(Default, Clone, Copy)]
    struct Sample {
        process: Duration,
        thread: Duration,
        process_cycles: u64,
        thread_cycles: u64,
    }

    type Rounds = [Sample; ROUNDS as usize];

    fn summary(samples: Rounds, active: bool) {
        let (phase, divisor) = if active {
            ("active/update", TICKS)
        } else {
            ("idle/interval", 1)
        };
        let times = |mut values: [Duration; ROUNDS as usize]| {
            // Don't let a below-resolution reading bias the three-round median.
            if active && values.contains(&Duration::ZERO) {
                return "unavailable".to_owned();
            }
            values.sort_unstable();
            format!("{:.3?}/{:.3?}", values[1] / divisor, values[2] / divisor)
        };
        let counts = |mut values: [u64; ROUNDS as usize]| {
            values.sort_unstable();
            format!(
                "{}/{}",
                values[1] / u64::from(divisor),
                values[2] / u64::from(divisor)
            )
        };
        eprintln!(
            "{ROUNDS} rounds {phase} median/worst: process_cpu={} ui_cpu={} process_cycles={} ui_cycles={}",
            times(samples.map(|s| s.process)),
            times(samples.map(|s| s.thread)),
            counts(samples.map(|s| s.process_cycles)),
            counts(samples.map(|s| s.thread_cycles)),
        );
    }

    #[derive(Default)]
    struct Counts {
        draws: u32,
        presents: u32,
        repeats: u32,
        frosted: u32,
        wakes: u32,
        other_events: u32,
    }

    struct Interval {
        start: Instant,
        process: Duration,
        thread: Duration,
        process_cycles: u64,
        thread_cycles: u64,
        counts: Counts,
    }

    impl Interval {
        fn begin() -> Self {
            Self {
                start: Instant::now(),
                process: cpu(true),
                thread: cpu(false),
                process_cycles: cycles(true),
                thread_cycles: cycles(false),
                counts: Counts::default(),
            }
        }

        fn report(&self, round: u32, phase: &str, cx: &Cx<'_, ()>) -> Sample {
            let elapsed = self.start.elapsed();
            let process = cpu(true) - self.process;
            let thread = cpu(false) - self.thread;
            let process_cycles = cycles(true) - self.process_cycles;
            let thread_cycles = cycles(false) - self.thread_cycles;
            let active = phase == "active";
            let percent = if active && thread.is_zero() {
                "unavailable".into()
            } else {
                format!(
                    "{:.2}%",
                    100. * thread.as_secs_f64() / elapsed.as_secs_f64()
                )
            };
            let c = &self.counts;
            eprintln!(
                "{round}/{ROUNDS} {phase}: wall={elapsed:.3?} process_cpu={} \
                 ui_cpu={} ui_one_core={percent} process_cycles={process_cycles} \
                 ui_cycles={thread_cycles} draws={} presents={} repeats={} \
                 Event::Wake={} other_events={} frosted_draws={} scale={} dpi={:.1} logical={:?}",
                time_text(process, active),
                time_text(thread, active),
                c.draws,
                c.presents,
                c.repeats,
                c.wakes,
                c.other_events,
                c.frosted,
                cx.scale(),
                cx.scale() * 96.,
                cx.size()
            );
            if active {
                eprintln!(
                    "UI/update including present: CPU={} cycles={}",
                    time_text(thread / TICKS, true),
                    thread_cycles / u64::from(TICKS)
                );
                assert_eq!(c.wakes, TICKS);
                assert!(c.presents >= TICKS, "missed active presentations");
            }
            Sample {
                process,
                thread,
                process_cycles,
                thread_cycles,
            }
        }
    }

    struct Probe {
        ui: Desktop,
        mica: bool,
        round: u32,
        interval: Interval,
        idle: Rounds,
        active: Rounds,
        complete: Rc<Cell<bool>>,
    }

    impl host::App for Probe {
        type Message = ();

        fn start(&mut self, cx: &mut Cx<'_, ()>) {
            if self.mica {
                let mut palette = theme::DARK;
                palette.title = [32; 3];
                palette.pane = palette.title;
                palette.bar = palette.title;
                cx.set_backdrop(Backdrop::Mica, &palette);
            }
            cx.timer_at("settled", Instant::now() + Duration::from_secs(2));
        }

        fn timer_fired(&mut self, cx: &mut Cx<'_, ()>, name: &str) {
            match name {
                "settled" | "active-end" => {
                    if name == "active-end" {
                        self.active[self.round as usize - 1] =
                            self.interval.report(self.round, "active", cx);
                        if self.round == ROUNDS {
                            summary(self.idle, false);
                            summary(self.active, true);
                            self.complete.set(true);
                            cx.exit();
                            return;
                        }
                    }
                    self.round += 1;
                    self.interval = Interval::begin();
                    cx.timer_at("idle-end", self.interval.start + Duration::from_secs(5));
                }
                "idle-end" => {
                    self.idle[self.round as usize - 1] =
                        self.interval.report(self.round, "idle", cx);
                    self.interval = Interval::begin();
                    cx.wake_at(self.interval.start);
                    cx.timer_at("active-end", self.interval.start + PERIOD * TICKS);
                }
                _ => unreachable!(),
            }
        }

        fn event(&mut self, cx: &mut Cx<'_, ()>, event: Event) {
            match event {
                Event::CloseRequested => cx.exit(),
                Event::Wake(_) => {
                    self.interval.counts.wakes += 1;
                    let n = self.interval.counts.wakes;
                    let tick = (self.round - 1) * TICKS + n;
                    let events = (1..=5)
                        .map(|i| {
                            json!({
                                "protocolVersion":1, "type":"job.event",
                                "payload":{"eventType":"updated", "job":job(i, tick)}
                            })
                        })
                        .collect();
                    self.ui.apply(Update::Events(events));
                    cx.request_redraw_all();
                    if n < TICKS {
                        cx.wake_at(self.interval.start + PERIOD * n);
                    }
                }
                _ => self.interval.counts.other_events += 1,
            }
        }

        fn draw(&mut self, cx: &mut Cx<'_, ()>, p: &mut Painter<'_>, _: Rect) {
            let (w, h) = cx.size();
            assert!(w >= 196. + 740., "too narrow for the docked inspector");
            self.ui.draw(p, Rect::new(0., 0., w, h));
            self.interval.counts.draws += 1;
            if cx.frosted() {
                self.interval.counts.frosted += 1;
                cx.frost(p, Rect::new(0., 0., w, 46.));
            }
        }

        fn presented(&mut self, _: &mut Cx<'_, ()>, report: &Presented) {
            assert!(report.error.is_none(), "softbuffer: {:?}", report.error);
            if report.ok && report.on_screen {
                if report.repeat {
                    self.interval.counts.repeats += 1;
                } else {
                    self.interval.counts.presents += 1;
                }
            }
        }
    }

    pub fn run(mica: bool, foreground: bool) {
        // The dedicated test process must also terminate if the event loop stalls.
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(60));
            eprintln!("window_500 timed out");
            std::process::exit(1);
        });
        let jobs: Vec<_> = (1..=500).map(|i| job(i, 0)).collect();
        let mut ui = Desktop::default();
        ui.dark = true;
        ui.apply(Update::Ready {
            hello: json!({"protocolVersion":1}),
            snapshot: json!({"jobs":jobs,"settings":{},"status":{"totalJobs":500,"activeDownloads":5}}),
        });
        ui.select(jobs[0]["id"].as_str().unwrap());
        let complete = Rc::new(Cell::new(false));
        let probe = Probe {
            ui,
            mica,
            round: 0,
            interval: Interval::begin(),
            idle: Rounds::default(),
            active: Rounds::default(),
            complete: complete.clone(),
        };
        let config = host::Config::new("Inbound synthetic window test")
            .size(1600., 1000.)
            .dark(true)
            .background(!foreground);
        eprintln!(
            "softbuffer, 500 jobs / 5 active, 2 Hz, foreground={foreground}, Mica requested={mica}"
        );
        host::run(config, probe).expect("test window event loop");
        assert!(complete.get(), "test window exited early");
    }
}

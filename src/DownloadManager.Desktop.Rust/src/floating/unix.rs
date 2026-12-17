//! The shared host drives one top-level window. Run a private host for the
//! pop-out, with only presentation state in and token-scoped gestures out.
use super::{Action, HEIGHT, View, WIDTH, hit, hit_wayland, supports_window_management};
use mdshared_ui::{
    cursor::Cursor,
    gfx::{Painter, Rect},
    host::{self, Button, Cx, Event},
    keys::KeyName,
    place, press,
};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufReader, BufWriter, Write},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
};
use winit::{
    dpi::{LogicalSize, PhysicalPosition},
    event::WindowEvent,
    window::WindowLevel,
};

const ARG: &str = "--floating-progress";
const REPORT_SHOWN: &str = "INBOUND_FLOATING_REPORT_SHOWN";
const HEADER: f32 = 38.;

#[derive(Clone, Deserialize, Serialize)]
struct Frame {
    view: View,
    visible: bool,
    revision: u64,
}

#[derive(Debug, Deserialize, Serialize)]
enum HelperEvent {
    Pin,
    Locate,
    Primary(u64),
    Shown(u64),
}

fn send(mut output: impl Write, value: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut output, value)?;
    // Separate JSON values even if the next one arrives in the same read.
    output.write_all(b"\n")?;
    output.flush()
}

pub(super) struct Window {
    child: Child,
    wake: mpsc::SyncSender<()>,
    latest: Arc<Mutex<Option<Frame>>>,
    frame: Option<Frame>,
}

impl Window {
    pub(super) fn new(notify: impl Fn(Action) + Send + 'static) -> io::Result<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg(ARG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().expect("piped helper stdin");
        let output = child.stdout.take().expect("piped helper stdout");
        let (wake, waiting) = mpsc::sync_channel(1);
        let latest = Arc::new(Mutex::new(None::<Frame>));
        let window = Self {
            child,
            wake,
            latest: latest.clone(),
            frame: None,
        };
        thread::Builder::new()
            .name("floating-write".into())
            .spawn(move || {
                let mut input = BufWriter::new(input);
                while waiting.recv().is_ok() {
                    let frame = latest.lock().unwrap().take();
                    if let Some(frame) = frame
                        && send(&mut input, &frame).is_err()
                    {
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("floating-read".into())
            .spawn(move || {
                let messages = serde_json::Deserializer::from_reader(BufReader::new(output))
                    .into_iter::<HelperEvent>();
                for message in messages {
                    notify(match message {
                        Ok(HelperEvent::Pin) => Action::Pin,
                        Ok(HelperEvent::Locate) => Action::Locate,
                        Ok(HelperEvent::Primary(revision)) => Action::PrimaryAt(revision),
                        Ok(HelperEvent::Shown(_)) => continue,
                        Err(_) => break,
                    });
                }
                // The OS close button, the in-window close button and a failed
                // renderer all end this one helper. The owner checks its token.
                notify(Action::Close);
            })?;
        Ok(window)
    }

    fn publish(&self, frame: Frame) {
        // Never write a potentially blocked pipe on the main UI thread.
        // One pending wake is enough: the writer always takes the newest frame.
        *self.latest.lock().unwrap() = Some(frame);
        let _ = self.wake.try_send(());
    }

    pub(super) fn show(&mut self, visible: bool) {
        if let Some(frame) = &mut self.frame {
            frame.visible = visible;
            frame.revision += 1;
            let frame = frame.clone();
            self.publish(frame);
        }
    }

    pub(super) fn present(&mut self, view: View, command_changed: bool) {
        let frame = Frame {
            revision: self.frame.as_ref().map_or(0, |f| f.revision) + u64::from(command_changed),
            visible: self.frame.as_ref().is_some_and(|f| f.visible),
            view,
        };
        // The first snapshot is sent by show(), avoiding a blank initial window.
        if self.frame.is_some() {
            self.publish(frame.clone());
        }
        self.frame = Some(frame);
    }

    pub(super) fn is_current(&self, revision: u64) -> bool {
        self.frame.as_ref().is_some_and(|f| f.revision == revision)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Click {
    action: Action,
    revision: Option<u64>,
}

struct Helper {
    frame: Frame,
    shown: Option<u64>,
    drawn: Option<u64>,
    pressed: press::Armed<Click>,
    window_management: bool,
    report_shown: bool,
}

impl Helper {
    fn new(frame: Frame) -> Self {
        Self {
            frame,
            shown: None,
            drawn: None,
            pressed: press::Armed::new(),
            window_management: true,
            report_shown: false,
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<Action> {
        if self.window_management {
            hit(x, y)
        } else {
            hit_wayland(x, y)
        }
    }

    fn target(&self, x: f32, y: f32) -> Option<Click> {
        let action = self.hit(x, y)?;
        let revision = if action == Action::Primary {
            Some(
                self.shown
                    .filter(|&r| self.frame.visible && r == self.frame.revision)?,
            )
        } else {
            None
        };
        Some(Click { action, revision })
    }

    fn set_frame(&mut self, frame: Frame) {
        if !frame.visible
            || (self.frame.revision != frame.revision
                && self
                    .pressed
                    .held()
                    .is_some_and(|c| c.action == Action::Primary))
        {
            self.pressed.cancel();
        }
        self.frame = frame;
    }

    fn apply_level(&self, cx: &Cx<'_, Option<Frame>>) {
        if self.window_management {
            cx.window().set_window_level(if self.frame.view.pinned {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            });
        }
    }

    fn report_native_show(&mut self, cx: &mut Cx<'_, Option<Frame>>) {
        if self.report_shown
            && let Some(revision) = self.shown
            && cx.window().is_visible() == Some(true)
        {
            self.report_shown = false;
            if send(io::stdout().lock(), &HelperEvent::Shown(revision)).is_err() {
                cx.exit();
            }
        }
    }
}

impl host::App for Helper {
    // None means EOF or invalid data: the parent is gone, so close the window.
    type Message = Option<Frame>;

    fn start(&mut self, cx: &mut Cx<'_, Self::Message>) {
        let window = cx.window();
        self.window_management = supports_window_management(window);
        window.set_resizable(false);
        window.set_max_inner_size(Some(LogicalSize::new(WIDTH, HEIGHT)));
        self.apply_level(cx);
        if self.window_management
            && let Some(area) = place::work_area(window)
        {
            let size = window.outer_size();
            let margin = (20. * cx.scale()).round() as u32;
            window.set_outer_position(PhysicalPosition::new(
                area.x + area.w.saturating_sub(size.width.saturating_add(margin)) as i32,
                area.y + area.h.saturating_sub(size.height.saturating_add(margin)) as i32,
            ));
        }
        let proxy = cx.proxy();
        let result = thread::Builder::new()
            .name("floating-input".into())
            .spawn(move || {
                let input = io::stdin().lock();
                let messages = serde_json::Deserializer::from_reader(input).into_iter::<Frame>();
                for message in messages {
                    let Ok(frame) = message else { break };
                    if !proxy.send(Some(frame)) {
                        return;
                    }
                }
                proxy.send(None);
            });
        if result.is_err() {
            cx.exit();
        }
    }

    fn event(&mut self, cx: &mut Cx<'_, Self::Message>, event: Event) {
        if press::is_lost(&event) {
            self.pressed.cancel();
        }
        match event {
            Event::Press {
                x,
                y,
                button: Button::Left,
                ..
            } => {
                self.pressed.cancel();
                if let Some(target) = self.target(x, y) {
                    self.pressed.press(target);
                } else if y < HEADER && self.hit(x, y).is_none() {
                    cx.drag_window();
                }
            }
            Event::Release {
                x,
                y,
                button: Button::Left,
            } => {
                let target = self.target(x, y);
                let Some(click) = self.pressed.release(target.as_ref()) else {
                    return;
                };
                let gesture = match click.action {
                    Action::Pin => Some(HelperEvent::Pin),
                    Action::Locate => Some(HelperEvent::Locate),
                    Action::Primary => click.revision.map(HelperEvent::Primary),
                    Action::Close => {
                        cx.exit();
                        None
                    }
                    _ => None,
                };
                if let Some(gesture) = gesture
                    && send(io::stdout().lock(), &gesture).is_err()
                {
                    cx.exit();
                }
            }
            Event::PointerMove { x, y } => cx.set_cursor(if self.target(x, y).is_some() {
                Cursor::Hand
            } else {
                Cursor::Default
            }),
            Event::PointerLeave => {
                self.pressed.cancel();
                cx.set_cursor(Cursor::Default);
            }
            Event::CloseRequested => cx.exit(),
            Event::Key(key) if key.name == Some(KeyName::Escape) => cx.exit(),
            _ => {}
        }
    }

    fn draw(&mut self, _cx: &mut Cx<'_, Self::Message>, p: &mut Painter, _damage: Rect) {
        self.frame.view.draw(p, self.window_management);
        self.drawn = Some(self.frame.revision);
    }

    fn presented(&mut self, cx: &mut Cx<'_, Self::Message>, report: &host::Presented) {
        if report.ok && report.on_screen {
            self.shown = self.drawn;
            self.report_native_show(cx);
        }
    }

    fn raw(&mut self, cx: &mut Cx<'_, Self::Message>, event: &WindowEvent) {
        if self.report_shown {
            match event {
                // X11 updates its cached visibility after dispatching Occluded.
                WindowEvent::Occluded(false) => cx.window().request_redraw(),
                WindowEvent::RedrawRequested => self.report_native_show(cx),
                _ => {}
            }
        }
    }

    fn message(&mut self, cx: &mut Cx<'_, Self::Message>, frame: Self::Message) {
        let Some(frame) = frame else {
            cx.exit();
            return;
        };
        let changed_level = frame.view.pinned != self.frame.view.pinned;
        self.set_frame(frame);
        if changed_level {
            self.apply_level(cx);
        }
        if self.window_management {
            if self.frame.visible {
                cx.show_window();
            } else {
                cx.hide_window();
            }
        }
        cx.request_redraw_all();
    }
}

/// Private subprocess mode; call before starting the desktop or the Host client.
#[doc(hidden)]
pub fn run_floating_helper() -> Result<(), Box<dyn std::error::Error>> {
    // Read the first frame without a BufReader: its read-ahead would otherwise
    // discard any bytes already read for later frames when the reader changes.
    let frame = serde_json::Deserializer::from_reader(io::stdin().lock())
        .into_iter::<Frame>()
        .next()
        .transpose()?;
    let Some(frame) = frame else { return Ok(()) };
    let config = host::Config::new("Inbound Download Progress")
        .app_id("io.inbound.downloads.progress")
        .size(WIDTH, HEIGHT)
        .min_size(WIDTH, HEIGHT)
        .dark(frame.view.dark)
        .background(true);
    let mut helper = Helper::new(frame);
    helper.report_shown = std::env::var_os(REPORT_SHOWN).is_some_and(|v| v == "1");
    host::run(config, helper)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::floating::Command;

    fn frame(revision: u64, command: Command) -> Frame {
        Frame {
            revision,
            visible: true,
            view: View {
                title: "file.zip".into(),
                status: "Downloading".into(),
                rate: "1 MB/s".into(),
                eta: "00:10".into(),
                progress: Some(0.5),
                command,
                pinned: true,
                dark: false,
                colors: [[0; 3]; 4],
            },
        }
    }

    #[test]
    fn floating_unix_primary_requires_the_presented_revision() {
        let mut helper = Helper::new(frame(1, Command::Pause));
        assert!(helper.target(250., 120.).is_none());
        helper.shown = Some(1);
        helper.pressed.press(helper.target(250., 120.).unwrap());

        // A rate update between press and release leaves the meaning intact.
        let mut newer = frame(1, Command::Pause);
        newer.view.progress = Some(0.6);
        helper.set_frame(newer);
        let target = helper.target(250., 120.);
        let clicked = helper.pressed.release(target.as_ref()).unwrap();
        assert_eq!(clicked.revision, Some(1));

        helper.pressed.press(helper.target(250., 120.).unwrap());
        helper.set_frame(frame(2, Command::Resume));
        assert!(helper.target(250., 120.).is_none());
        helper.shown = Some(2);
        let target = helper.target(250., 120.);
        assert!(helper.pressed.release(target.as_ref()).is_none());
    }

    #[test]
    fn floating_unix_visibility_change_cancels_held_controls() {
        let mut helper = Helper::new(frame(1, Command::Pause));
        let pin = helper.target(220., 15.);
        helper.pressed.press(pin.unwrap());
        let mut hidden = frame(2, Command::Pause);
        hidden.visible = false;
        helper.set_frame(hidden);
        assert!(helper.pressed.release(pin.as_ref()).is_none());
    }

    #[test]
    fn floating_unix_wayland_offers_selection_and_close_instead_of_pin() {
        let mut helper = Helper::new(frame(1, Command::Details));
        helper.window_management = false;
        assert_eq!(helper.hit(220., 15.), Some(Action::Locate));
        assert_eq!(helper.hit(265., 15.), Some(Action::Locate));
        assert_eq!(helper.hit(300., 15.), Some(Action::Close));
        for x in 0..WIDTH as u32 {
            assert_ne!(helper.hit(x as f32, 15.), Some(Action::Pin));
        }
    }
}

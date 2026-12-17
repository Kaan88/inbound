//! The miniature is bound to one download, never to the current selection.
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
use crate::inspector;
use mdshared_ui::gfx::{
    Face::{Semibold, Ui},
    Gfx, Painter, Rect, Rgb,
};
use serde_json::Value;
use uuid::Uuid;

pub(crate) use crate::ipc::FloatingAction as Action;
#[cfg(unix)]
pub use unix::run_floating_helper;

const WIDTH: f32 = 328.;
const HEIGHT: f32 = 154.;

#[cfg(unix)]
pub(crate) fn supports_window_management(window: &winit::window::Window) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    !matches!(
        window.window_handle().map(|handle| handle.as_raw()),
        Ok(RawWindowHandle::Wayland(_))
    )
}

const BUTTONS: [(Action, Rect); 4] = [
    (Action::Pin, Rect::new(214., 4., 34., 30.)),
    (Action::Locate, Rect::new(250., 4., 34., 30.)),
    (Action::Close, Rect::new(286., 4., 34., 30.)),
    (Action::Primary, Rect::new(232., 104., 82., 32.)),
];
const SELECT_IN_INBOUND: Rect = Rect::new(166., 4., 118., 30.);

fn hit(x: f32, y: f32) -> Option<Action> {
    hit_buttons(&BUTTONS, x, y)
}

#[cfg(unix)]
fn hit_wayland(x: f32, y: f32) -> Option<Action> {
    hit_buttons(
        &[(Action::Locate, SELECT_IN_INBOUND), BUTTONS[2], BUTTONS[3]],
        x,
        y,
    )
}

fn hit_buttons(buttons: &[(Action, Rect)], x: f32, y: f32) -> Option<Action> {
    buttons
        .iter()
        .find(|(_, r)| x >= r.x && x < r.right() && y >= r.y && y < r.bottom())
        .map(|b| b.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(unix, derive(serde::Serialize, serde::Deserialize))]
pub(crate) enum Command {
    Pause,
    Resume,
    Folder,
    Details,
}
impl Command {
    pub(crate) fn for_job(job: &Value, write: bool, folder: bool) -> Self {
        if folder && job["state"] == "completed" {
            Self::Folder
        } else if write && job["canPause"] == true {
            Self::Pause
        } else if write && job["canResume"] == true {
            Self::Resume
        } else {
            Self::Details
        }
    }
}

#[derive(PartialEq)]
#[cfg_attr(unix, derive(Clone, serde::Serialize, serde::Deserialize))]
struct View {
    title: String,
    status: String,
    rate: String,
    eta: String,
    progress: Option<f64>,
    command: Command,
    pinned: bool,
    dark: bool,
    #[cfg(windows)]
    scale: f32,
    colors: [Rgb; 4],
}
impl View {
    #[cfg(windows)]
    fn paint(&self, gfx: &mut Gfx) -> mdshared_text::Bitmap {
        let mut bmp = mdshared_text::Bitmap::new(
            (WIDTH * self.scale).round() as u32,
            (HEIGHT * self.scale).round() as u32,
        );
        let mut p = Painter::new(&mut bmp, gfx, self.scale);
        self.draw(&mut p, true);
        bmp
    }

    fn draw(&self, p: &mut Painter<'_>, window_management: bool) {
        let [bg, ink, line, accent] = self.colors;
        p.fill(Rect::new(0., 0., WIDTH, HEIGHT), bg);
        #[cfg(target_os = "macos")]
        crate::desktop::mac_title::draw(
            p,
            Rect::new(0., 0., BUTTONS[0].1.x, 38.),
            if self.pinned {
                "Always on top"
            } else {
                "Hide with app"
            },
            ink,
        );
        #[cfg(not(target_os = "macos"))]
        p.text(
            Ui,
            12.,
            14.,
            19.,
            match (self.pinned, window_management) {
                (true, true) => "Always on top",
                (false, true) => "Hide with Inbound",
                (_, false) => "Progress",
            },
            ink,
            192.,
        );
        if !window_management {
            p.frame(SELECT_IN_INBOUND, 6., bg, line);
            p.text_center(Ui, 12., SELECT_IN_INBOUND, "Select in Inbound", ink);
        }
        for ((action, r), icon) in BUTTONS.iter().zip([
            "M5 2H11L10 4V8L13 10H3L6 8V4ZM8 10V15",
            "M2 3H14V13H2ZM2 6H14",
            "M4 4L12 12M4 12L12 4",
        ]) {
            if !window_management && *action != Action::Close {
                continue;
            }
            p.icon(
                icon,
                16.,
                r.cx(),
                r.cy(),
                if self.pinned && *action == Action::Pin {
                    accent
                } else {
                    ink
                },
            );
        }
        crate::shell::heading(p, Rect::new(14., 40., 300., 24.), &self.title, ink);
        let meter = Rect::new(14., 76., 300., 6.);
        p.rbox(meter, 3., line);
        if let Some(f) = self.progress.filter(|f| *f > 0.) {
            let w = meter.w * f as f32;
            p.rbox(Rect { w, ..meter }, 3f32.min(w / 2.), accent);
        }
        let percent = self
            .progress
            .map(inspector::percent)
            .unwrap_or_else(|| "—".into());
        p.text(Semibold, 13., 14., 110., &percent, ink, 54.);
        p.text(Ui, 12., 70., 110., &self.rate, accent, 148.);
        let status = if self.eta.is_empty() {
            self.status.clone()
        } else {
            format!("{} · {} left", self.status, self.eta)
        };
        let text = p.elide(Ui, 12., &status, 208.);
        p.text(Ui, 12., 14., 132., &text, ink, 208.);
        let r = BUTTONS[3].1;
        p.frame(r, 6., bg, line);
        p.text_center(
            Ui,
            12.,
            r,
            match self.command {
                Command::Pause => "Pause",
                Command::Resume => "Resume",
                Command::Folder => "Folder",
                Command::Details if !window_management => "Select",
                Command::Details => "Details",
            },
            ink,
        );
    }
}

pub(crate) struct Floating {
    pub(crate) token: Uuid,
    pub(crate) job: String,
    pub(crate) pinned: bool,
    #[cfg(windows)]
    window: windows::Window,
    #[cfg(unix)]
    window: unix::Window,
    last: Option<View>,
    visible: bool,
}
impl Floating {
    pub(crate) fn open(
        job: String,
        notify: impl Fn(Uuid, Action) + Send + Sync + 'static,
    ) -> Option<Self> {
        let token = Uuid::new_v4();
        let post = std::sync::Arc::new(notify);
        let notify = post.clone();
        #[cfg(windows)]
        let window = windows::Window::new(move |action| notify(token, action))?;
        #[cfg(unix)]
        let window = unix::Window::new(move |action| notify(token, action)).ok()?;
        post(token, Action::Redraw);
        Some(Self {
            token,
            job,
            pinned: true,
            window,
            last: None,
            visible: false,
        })
    }
    pub(crate) fn displayed(&self) -> Option<Command> {
        self.last.as_ref().map(|v| v.command)
    }
    #[cfg(unix)]
    pub(crate) fn primary_at(&self, revision: u64) -> Option<Command> {
        if !self.visible || !self.window.is_current(revision) {
            return None;
        }
        self.displayed()
    }
    pub(crate) fn invalidate(&mut self) {
        self.last = None;
    }
    pub(crate) fn visibility(&mut self, away: bool) {
        let visible = self.pinned || !away;
        if self.visible != visible && self.last.is_some() {
            self.visible = visible;
            self.window.show(visible);
        }
    }
    pub(crate) fn sync(
        &mut self,
        job: &Value,
        online: bool,
        command: Command,
        dark: bool,
        contrast: Option<&mdshared_ui::tokens::SystemColors>,
        gfx: &mut Gfx,
    ) {
        #[cfg(unix)]
        let _ = gfx;
        let active = online && job["state"] == "downloading";
        let view = View {
            title: job["fileName"].as_str().unwrap_or("Download").into(),
            status: if online {
                inspector::label(job["state"].as_str().unwrap_or(""))
            } else {
                "Disconnected".into()
            },
            rate: if active {
                inspector::speed(&job["bytesPerSecond"])
            } else {
                String::new()
            },
            eta: if active && job["estimatedRemaining"].is_string() {
                inspector::eta(&job["estimatedRemaining"])
            } else {
                String::new()
            },
            progress: inspector::progress(job).map(|v| v.clamp(0., 1.)),
            command,
            pinned: self.pinned,
            dark,
            #[cfg(windows)]
            scale: self.window.scale(),
            colors: if let Some(c) = contrast {
                [c.window, c.window_text, c.window_text, c.hot_light]
            } else if dark {
                [[32, 32, 32], [245, 245, 245], [78, 78, 78], [107, 188, 255]]
            } else {
                [[250, 250, 250], [30, 30, 30], [206, 206, 206], [0, 94, 174]]
            },
        };
        if self.last.as_ref() != Some(&view) {
            let command_changed = self.displayed() != Some(command);
            // Don't turn a held Pause into Resume or Open folder on release.
            #[cfg(windows)]
            {
                if command_changed {
                    self.window.cancel_primary();
                }
                self.window
                    .present(view.paint(gfx), dark, self.pinned, self.visible);
            }
            #[cfg(unix)]
            self.window.present(view.clone(), command_changed);
            self.last = Some(view);
        }
    }
}

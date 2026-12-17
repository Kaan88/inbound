//! G29. Lives with the shell, not the transient Info dialog. Only local Host
//! snapshots/replies may provide paths or authorize browser registration.
use super::{Colors, Painter, Rect, Semibold, Ui, Value, Wrap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

const TITLE: &str = "Send downloads from your browser to Inbound";
const MESSAGE: &str = "Get the Inbound extension for Chrome, Edge or Firefox, and downloads you start there come here.";
const UNAVAILABLE: &str = "The diagnostics folder is not available yet.";
const PORTABLE: &str = "This is a separate test or portable copy of Inbound, so it doesn't change the browser registration of the installed app.";
const SETUP: &str = "This copy of Inbound wasn't installed by Setup, so there is nothing here to repair the registration with. Run Setup again to repair it.";

#[derive(Default)]
pub struct Browser {
    done: bool,
    hint: bool,
    diagnostics: Option<PathBuf>,
    broken: Option<String>,
    confirmation: Option<String>,
    running: Option<Receiver<Result<(), String>>>,
}

impl Browser {
    /// Restore/save `extensionHintDone` with the shell's local UI preferences.
    pub fn restore(&mut self, done: bool) {
        self.done |= done;
        self.hint &= !self.done;
    }

    pub fn done(&self) -> bool {
        self.done
    }

    pub fn dismiss(&mut self) {
        self.restore(self.hint);
    }

    /// Call on connection changes, local host.statusResult, jobs.snapshot,
    /// job changes and after merging extensions.seen's `seen` into host_status.
    pub fn update(&mut self, local_online: bool, status: &Value, jobs: &[Value]) {
        self.hint = false;
        let integration = status["browserIntegration"].as_str().unwrap_or_default();
        self.broken = (cfg!(windows)
            && local_online
            && (integration == "native host not registered" || integration.starts_with("on; ")))
        .then(|| integration.to_owned());
        if self.confirmation != self.broken {
            self.cancel();
        }
        if !local_online {
            return;
        }
        // Retain this PC's folder when switching to a paired server.
        if let Some(dir) = status.get("stateDirectory") {
            self.diagnostics = dir.as_str().map(PathBuf::from);
        }
        let Some(seen) = status["extensionsSeen"].as_object() else {
            return; // Older Hosts can't distinguish unknown from never connected.
        };
        if self.done {
            return;
        }
        self.done = seen.keys().any(|key| {
            matches!(
                key.as_str(),
                "chrome" | "edge" | "firefox" | "chromium" | "unknown"
            )
        }) || jobs.iter().any(|job| {
            matches!(
                job["source"].as_str(),
                Some("chromeAuto" | "chromeContextMenu")
            )
        });
        self.hint = !self.done && integration != "disabled";
    }

    /// Paint before the job list and advance its top by the returned height.
    pub fn draw_hint(
        &self,
        p: &mut Painter<'_>,
        area: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) -> f32 {
        if !self.hint || area.w < 180. {
            return 0.;
        }
        let c = Colors::new(dark);
        let narrow = area.w < 640.;
        let width = area.w - if narrow { 24. } else { 190. };
        let title_h = p.paragraph_height_wrapped(Semibold, 13., width, TITLE, Wrap::Anywhere);
        let text_h = title_h + p.paragraph_height_wrapped(Ui, 12., width, MESSAGE, Wrap::Anywhere);
        let h = text_h + if narrow { 56. } else { 18. };
        if h > area.h {
            return 0.;
        }
        let r = Rect::new(area.x, area.y, area.w, h);
        p.frame(r, 6., c.card, c.edge);
        p.paragraph_wrapped(
            Semibold,
            13.,
            r.x + 12.,
            r.y + 8.,
            width,
            TITLE,
            c.text,
            Wrap::Anywhere,
        );
        p.paragraph_wrapped(
            Ui,
            12.,
            r.x + 12.,
            r.y + 9. + title_h,
            width,
            MESSAGE,
            c.muted,
            Wrap::Anywhere,
        );
        let y = if narrow {
            r.bottom() - 38.
        } else {
            r.y + (h - 30.) / 2.
        };
        // Get it opens the existing store dialog; only Not now dismisses.
        for (x, w, label, id, primary) in [
            (166., 68., "Get it", "browser-ext", true),
            (90., 78., "Not now", "browser.dismiss", false),
        ] {
            let b = Rect::new(r.right() - x, y, w, 30.);
            p.frame(b, 5., if primary { c.accent } else { c.bar }, c.edge);
            p.text_center(Semibold, 12., b, label, if primary { c.on } else { c.text });
            hit(b, id);
        }
        h
    }

    pub fn diagnostics(&self) -> Result<(), &'static str> {
        let path = self.diagnostics.as_deref().ok_or(UNAVAILABLE)?;
        if !path.is_absolute()
            || (cfg!(windows) && path.to_string_lossy().starts_with(['\\', '/']))
            || !path.is_dir()
        {
            return Err(UNAVAILABLE);
        }
        open(path)
            .then_some(())
            .ok_or("Could not open the diagnostics folder.")
    }

    pub fn can_repair(&self) -> bool {
        self.broken.is_some() && self.running.is_none()
    }
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn ask(&mut self) -> Result<(), &'static str> {
        if !self.can_repair() {
            return Err("Repair is unavailable.");
        }
        installed_plan()?;
        self.confirmation.clone_from(&self.broken);
        Ok(())
    }

    pub fn cancel(&mut self) {
        self.confirmation = None;
    }

    pub fn confirming(&self) -> bool {
        self.confirmation.is_some()
    }

    pub fn draw_confirmation(
        &self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        let Some(message) = self.confirmation() else {
            return;
        };
        let c = Colors::new(dark);
        p.fill_a(bounds, [0; 3], if dark { 0.54 } else { 0.28 });
        hit(bounds, "browser.cancel");
        let w = (bounds.w * 0.94).min(500.);
        let width = (w - 36.).max(1.);
        let text_h = p.paragraph_height_wrapped(Ui, 13., width, &message, Wrap::Anywhere);
        let h = (text_h + 122.).min(bounds.h);
        let r = Rect::new(bounds.x + (bounds.w - w) / 2., bounds.cy() - h / 2., w, h);
        p.shadow(r, 10., dark);
        p.frame(r, 10., c.popup, c.edge);
        hit(r, "browser.body");
        p.text(
            Semibold,
            16.,
            r.x + 18.,
            r.y + 25.,
            "Repair browser integration",
            c.text,
            width,
        );
        let view = Rect::new(r.x + 18., r.y + 48., width, (h - 106.).max(0.));
        let old = p.clip(view);
        p.paragraph_wrapped(
            Ui,
            13.,
            view.x,
            view.y,
            width,
            &message,
            c.text,
            Wrap::Anywhere,
        );
        p.restore(old);
        // Don't allow confirmation when the explanation cannot be displayed.
        let can_fit = view.h >= text_h && width >= 192.;
        for (offset, label, id, primary) in [
            (210., "Repair", "browser.confirm", true),
            (110., "Cancel", "browser.cancel", false),
        ] {
            if primary && !can_fit {
                continue;
            }
            let b = Rect::new(r.right() - offset, r.bottom() - 44., 92., 30.);
            p.frame(b, 5., if primary { c.accent } else { c.card }, c.edge);
            p.text_center(Semibold, 13., b, label, if primary { c.on } else { c.text });
            hit(b, id);
        }
    }

    pub fn confirmation(&self) -> Option<String> {
        let status = self.confirmation.as_ref()?;
        Some(format!(
            "Inbound's background program says: {status}.\n\nRepair registers Inbound with Chrome, Edge and Firefox again, so the extension can reach it. A registration that belongs to another program isn't replaced."
        ))
    }

    pub fn confirm(&mut self) -> Result<(), String> {
        if self.confirmation.take().is_none() || !self.can_repair() {
            return Err("Repair is unavailable.".into());
        }
        let plan = installed_plan()?;
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("browser-repair".into())
            .spawn(move || {
                let _ = tx.send(plan.run());
            })
            .map_err(|e| e.to_string())?;
        self.running = Some(rx);
        Ok(())
    }

    /// Poll on the shell tick. Refresh local host.status after either outcome.
    pub fn poll(&mut self) -> Option<Result<&'static str, String>> {
        let result = match self.running.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("Repair stopped unexpectedly.".into()),
        };
        self.running = None;
        Some(
            result
                .map(|()| "Browser integration repaired.")
                .map_err(|e| format!("The registration couldn't be repaired. {e}")),
        )
    }
}

pub fn open_notices() -> bool {
    std::env::current_exe().is_ok_and(|exe| {
        let file = exe.with_file_name("THIRD-PARTY-NOTICES.md");
        file.is_absolute() && !file.is_symlink() && mdshared_ui::platform::open_file(&file, &["md"])
    })
}

#[cfg(windows)]
fn open(path: &Path) -> bool {
    use windows::{
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        core::{HSTRING, w},
    };
    let file = HSTRING::from(path.as_os_str());
    let result = unsafe { ShellExecuteW(None, w!("open"), &file, None, None, SW_SHOWNORMAL) };
    result.0 as isize > 32
}

#[cfg(not(windows))]
fn open(path: &Path) -> bool {
    std::process::Command::new(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    })
    .arg(path)
    .spawn()
    .is_ok()
}

struct Plan {
    app: PathBuf,
    script: PathBuf,
}

fn installed_plan() -> Result<Plan, &'static str> {
    let separate = ["DOWNLOADMANAGER_DATA", "DOWNLOADMANAGER_INSTANCE"]
        .iter()
        .any(|key| {
            std::env::var_os(key).is_some_and(|value| !value.to_string_lossy().trim().is_empty())
        });
    let exe = std::env::current_exe().map_err(|_| SETUP)?;
    Plan::check(exe.parent().ok_or(SETUP)?, separate, Path::is_file)
}

impl Plan {
    fn check(
        app: &Path,
        separate: bool,
        exists: impl Fn(&Path) -> bool,
    ) -> Result<Self, &'static str> {
        if separate {
            return Err(PORTABLE);
        }
        let script = app.parent().ok_or(SETUP)?.join("register-native-host.ps1");
        if !exists(&script) || !exists(&app.join("DownloadManager.NativeHost.exe")) {
            return Err(SETUP);
        }
        Ok(Self {
            app: app.to_owned(),
            script,
        })
    }

    fn command(&self, root: &Path) -> tokio::process::Command {
        let mut cmd = tokio::process::Command::new(
            root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        );
        #[cfg(windows)]
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&self.script)
        .arg("-AppDir")
        .arg(&self.app)
        .kill_on_drop(true);
        cmd
    }

    fn run(&self) -> Result<(), String> {
        let root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|p| cfg!(windows) && p.is_absolute())
            .ok_or("Windows PowerShell is unavailable.")?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        runtime.block_on(async {
            let output = tokio::time::timeout(
                std::time::Duration::from_secs(60),
                self.command(&root).output(),
            )
            .await
            .map_err(|_| "It took too long and was stopped.")?
            .map_err(|e| e.to_string())?;
            if output.status.success() {
                return Ok(());
            }
            Err(String::from_utf8_lossy(&output.stderr)
                .lines()
                .map(str::trim)
                .find(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("The script ended with {}.", output.status)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unavailable_remote_and_disabled_do_not_consume_the_hint() {
        let mut b = Browser::default();
        let mut status = json!({"extensionsSeen": {}, "stateDirectory":"local"});
        b.update(true, &Value::Null, &[]);
        assert!(!b.hint);
        b.update(true, &status, &[]);
        assert!(b.hint);
        b.update(
            false,
            &json!({"extensionsSeen":{"edge":"today"}, "stateDirectory":"remote"}),
            &[],
        );
        assert_eq!(b.diagnostics.as_deref(), Some(Path::new("local")));
        assert!(!b.hint && !b.done());
        status["browserIntegration"] = json!("disabled");
        b.update(true, &status, &[]);
        assert!(!b.hint && !b.done());
        status["browserIntegration"] = json!("on");
        b.update(true, &status, &[]);
        b.dismiss();
        let mut restarted = Browser::default();
        restarted.restore(b.done());
        restarted.update(true, &status, &[]);
        assert!(restarted.done() && !restarted.hint);
    }

    #[test]
    fn live_and_historical_evidence_dismiss_permanently() {
        for name in ["chrome", "edge", "firefox", "unknown", "chromium"] {
            let mut b = Browser::default();
            let mut status = json!({"extensionsSeen":{"future":"today"}});
            b.update(true, &status, &[json!({"source":"cli"})]);
            assert!(b.hint);
            status["extensionsSeen"][name] = json!("2026-12-15T00:00:00Z");
            b.update(true, &status, &[]);
            b.update(true, &json!({"extensionsSeen":{}}), &[]);
            assert!(b.done() && !b.hint);
        }
        for source in ["chromeAuto", "chromeContextMenu"] {
            let mut b = Browser::default();
            b.update(
                true,
                &json!({"extensionsSeen":{}}),
                &[json!({"source":source})],
            );
            assert!(b.done());
        }
    }

    #[cfg(unix)]
    #[test]
    fn windows_registration_status_cannot_enable_repair_on_unix() {
        let mut b = Browser::default();
        for state in [
            "native host not registered",
            "on; can't reach Inbound in Edge",
        ] {
            b.update(true, &json!({"browserIntegration": state}), &[]);
            assert!(!b.can_repair());
            assert!(b.ask().is_err());
            assert!(!b.confirming());
            assert!(b.confirm().is_err());
        }
    }

    #[test]
    fn setup_only_and_never_force() {
        let app = Path::new("Inbound Download Manager/app");
        assert!(matches!(Plan::check(app, true, |_| true), Err(PORTABLE)));
        for missing in ["register-native-host.ps1", "DownloadManager.NativeHost.exe"] {
            assert!(matches!(
                Plan::check(app, false, |p| !p.ends_with(missing)),
                Err(SETUP)
            ));
        }
        let plan = Plan::check(app, false, |_| true).unwrap();
        let command = plan.command(Path::new("Windows"));
        let args: Vec<_> = command.as_std().get_args().collect();
        assert_eq!(
            args[5],
            app.parent()
                .unwrap()
                .join("register-native-host.ps1")
                .as_os_str()
        );
        assert_eq!(args[6], "-AppDir");
        assert_eq!(args[7], app.as_os_str());
        assert_eq!(args.len(), 8);
        assert!(!args.iter().any(|a| *a == "-Force"));
    }

    #[test]
    fn switching_hosts_invalidates_confirmation_and_completion_is_consumed_once() {
        let mut b = Browser::default();
        let status = json!({"browserIntegration":"on; can't reach Inbound in Chrome"});
        b.update(true, &status, &[]);
        assert_eq!(b.can_repair(), cfg!(windows));
        b.confirmation = Some("native host not registered".into());
        b.update(false, &status, &[]);
        assert!(b.confirmation().is_none() && b.confirm().is_err());
        for result in [Ok(()), Err("conflict".to_owned())] {
            let (tx, rx) = mpsc::channel();
            b.running = Some(rx);
            assert!(b.poll().is_none() && !b.can_repair());
            tx.send(result.clone()).unwrap();
            assert_eq!(b.poll().unwrap().is_ok(), result.is_ok());
            assert!(b.poll().is_none());
        }
    }
}

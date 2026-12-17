//! This PC navigation. Only user-entered text expands environment variables.
//! Stars and pane choices belong to the desktop UI, never to a remote's DTO.
use super::*;
use std::path::{Component, Prefix};

#[path = "addresses.rs"]
mod addresses;

const MAX_STARS: usize = 20;

#[derive(Default)]
pub(super) struct LocalNavigation {
    two: bool,
    unlinked: bool,
    stars: Vec<Value>,
    downloads: String,
    followed: Option<(Value, String)>,
    probe: Option<mpsc::Receiver<Option<String>>>,
}

fn expand(input: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut rest = input.trim().trim_matches('"');
    let mut out = String::new();
    while let Some((literal, tail)) = rest.split_once('%') {
        out.push_str(literal);
        if let Some((key, suffix)) = tail.split_once('%')
            && !key.is_empty()
            && !key.contains(['=', '\0'])
            && let Some(value) = lookup(key)
        {
            out.push_str(&value);
            rest = suffix;
        } else {
            // Keep unknown variables literal; the next '%' may start a known one.
            out.push('%');
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

fn full_path(path: &str) -> bool {
    let p = Path::new(path);
    if !p.is_absolute() || path.chars().any(char::is_control) {
        return false;
    }
    match p.components().next() {
        Some(Component::Prefix(prefix)) => {
            matches!(prefix.kind(), Prefix::Disk(_) | Prefix::UNC(_, _))
        }
        _ => !cfg!(windows),
    }
}

#[cfg(unix)]
pub(super) fn same(a: &str, b: &str) -> bool {
    Path::new(a) == Path::new(b)
}

#[cfg(not(unix))]
pub(super) fn same(a: &str, b: &str) -> bool {
    let key = |s: &str| {
        s.trim_end_matches(['/', '\\'])
            .replace('/', "\\")
            .to_uppercase()
    };
    key(a) == key(b)
}

fn local_leaf(part: &str) -> bool {
    if !leaf(part)
        || part.ends_with(['.', ' '])
        || part.contains([':', '<', '>', '"', '|', '?', '*'])
        || part.chars().any(char::is_control)
    {
        return false;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
    })
}

fn linked_folder(base: &str, root: &str, shown: &str) -> Option<String> {
    if !full_path(base) || !shown.starts_with('/') {
        return None;
    }
    let root = root.trim_matches('/');
    let shown = shown.trim_matches('/');
    let inside = if root.is_empty() {
        shown
    } else if shown == root {
        ""
    } else {
        shown.strip_prefix(root)?.strip_prefix('/')?
    };
    let mut path = Path::new(base).to_owned();
    for part in inside.split('/').filter(|p| !p.is_empty()) {
        if !local_leaf(part) {
            return None;
        }
        path.push(part);
    }
    path.into_os_string().into_string().ok()
}

// A server-supplied component must not take automatic navigation through
// a junction or symlink. Probe on the listing worker, including sleeping shares.
fn real_directory(path: &str) -> bool {
    Path::new(path)
        .ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .all(|p| {
            let Ok(meta) = p.symlink_metadata() else {
                return false;
            };
            #[cfg(windows)]
            if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0 {
                return false;
            }
            meta.is_dir()
        })
}

impl Sites {
    /// Restore once before opening a site. `downloads` is the local Host's
    /// defaultDownloadDirectory, not a value from a managed connection.
    pub(crate) fn restore_local_navigation(&mut self, ui: &Value, downloads: &str) {
        self.transfer_height = ui["transferHeight"]
            .as_f64()
            .filter(|v| (1.0..=16384.).contains(v))
            .map(|h| h as f32);
        let mut stars = Vec::<Value>::new();
        for path in rows(ui, "localStarredFolders")
            .iter()
            .filter_map(Value::as_str)
        {
            if full_path(path) && !stars.iter().any(|v| same(v.as_str().unwrap(), path)) {
                stars.push(json!(path));
                if stars.len() == MAX_STARS {
                    break;
                }
            }
        }
        self.local_nav = LocalNavigation {
            two: ui["sitesTwoPanes"] == true,
            unlinked: ui["sitesLinked"] == false,
            stars,
            downloads: downloads.into(),
            ..Default::default()
        };
    }

    pub(crate) fn save_local_navigation(&self, ui: &mut Value) {
        ui["transferHeight"] = json!(self.transfer_height);
        ui["sitesTwoPanes"] = json!(self.local_nav.two);
        ui["sitesLinked"] = json!(!self.local_nav.unlinked);
        ui["localStarredFolders"] = Value::Array(self.local_nav.stars.clone());
    }

    pub(super) fn apply_pane_choice(&mut self) {
        self.two = self.local_nav.two && (self.local_allowed() || has(&self.hello, "folders"));
    }

    pub(super) fn local_stars(&self) -> &[Value] {
        if self.local_allowed() && !self.has_second() {
            &self.local_nav.stars
        } else {
            &[]
        }
    }

    pub(super) fn local_starred(&self) -> bool {
        self.local.ready
            && self
                .local_stars()
                .iter()
                .any(|v| v.as_str().is_some_and(|path| same(path, &self.local.path)))
    }

    pub(super) fn can_link_local(&self) -> bool {
        self.two
            && !self.has_second()
            && self.local_allowed()
            && full_path(text(&self.site, "localFolder"))
    }

    pub(super) fn local_linked(&self) -> bool {
        self.can_link_local() && !self.local_nav.unlinked
    }

    pub(super) fn local_follow_pending(&self) -> bool {
        self.local_nav.probe.is_some()
    }

    pub(super) fn cancel_local_follow(&mut self) {
        self.local_nav.probe = None;
    }

    pub(super) fn poll_local_follow(&mut self) -> bool {
        let Some(rx) = &self.local_nav.probe else {
            return false;
        };
        let result = rx.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return false;
        }
        self.cancel_local_follow();
        if let Ok(Some(path)) = result
            && self.two
            && !self.has_second()
            && self.local_allowed()
            && self.remote.ready
            && self
                .local_nav
                .followed
                .as_ref()
                .is_some_and(|(site, shown)| {
                    *site == identity(&self.site) && *shown == self.remote.path
                })
        {
            self.read_local(&path);
        }
        true
    }

    pub(super) fn follow_local(&mut self) {
        if !self.two
            || self.has_second()
            || !self.local_allowed()
            || !self.remote.ready
            || self.id().is_empty()
        {
            return;
        }
        let anchor = (identity(&self.site), self.remote.path.clone());
        if self.local_nav.followed.as_ref() == Some(&anchor)
            && (self.local.ready || self.local_rx.is_some() || self.local_follow_pending())
        {
            return;
        }
        self.local_nav.followed = Some(anchor);
        self.cancel_local_follow();
        let base = text(&self.site, "localFolder");
        let target = if self.local_linked() {
            linked_folder(base, text(&self.site, "remoteFolder"), &self.remote.path)
        } else {
            None
        };
        if self.local.ready && target.as_ref().is_none_or(|p| same(p, &self.local.path)) {
            return;
        }
        let mut choices: Vec<_> = target.into_iter().collect();
        if !self.local.ready && self.local_rx.is_none() {
            choices.extend(
                [
                    base.to_owned(),
                    self.local_nav.downloads.clone(),
                    std::env::var("USERPROFILE").unwrap_or_default(),
                ]
                .into_iter()
                .filter(|p| full_path(p)),
            );
        }
        if choices.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.local_nav.probe = Some(rx);
        std::thread::spawn(move || {
            // A missing matching subfolder leaves This PC where it was.
            let _ = tx.send(choices.into_iter().find(|path| real_directory(path)));
        });
    }

    pub(super) fn local_navigation_action(&mut self, id: &str) -> bool {
        match id {
            "one" | "two" => {
                if id == "two" && !self.local_allowed() && !has(&self.hello, "folders") {
                    return true;
                }
                self.local_nav.two = id == "two";
                self.apply_pane_choice();
                if self.two {
                    self.follow_local();
                } else {
                    self.cancel_local_follow();
                }
                return true;
            }
            "localPath" | "localStar" | "localStars" | "localLink" => {}
            _ => return false,
        }
        if !self.two || self.has_second() || !self.local_allowed() || self.id().is_empty() {
            return true;
        }
        match id {
            "localPath" => {
                let path = self.local.path.clone();
                self.single(Dialog::Path, "localPath", "Folder on this PC", &path);
            }
            "localStars" => {
                self.reset_dialog();
                self.dialog = Dialog::LocalStars;
            }
            "localStar" if self.local.ready && full_path(&self.local.path) => {
                let path = &self.local.path;
                let remove = self.local_starred();
                let stars = &mut self.local_nav.stars;
                stars.retain(|v| v.as_str().is_some_and(|p| !same(p, path)));
                if !remove {
                    stars.insert(0, json!(path));
                    stars.truncate(MAX_STARS);
                }
            }
            "localLink" if self.can_link_local() => {
                self.local_nav.unlinked = !self.local_nav.unlinked;
                self.local_nav.followed = None;
                self.cancel_local_follow();
                if self.local_linked() {
                    self.follow_local();
                }
            }
            _ => {}
        }
        true
    }

    pub(super) fn local_dialog_action(&mut self, id: &str) -> bool {
        if self.pasted_address_submit(id) {
            return true;
        }
        let typed = self.dialog == Dialog::Path
            && id == "submit"
            && self.fields.first().is_some_and(|e| e.key == "localPath");
        if !typed && !(self.dialog == Dialog::LocalStars && id.starts_with("star:")) {
            return false;
        }
        if !self.local_allowed() || self.has_second() || !self.two || self.id().is_empty() {
            self.reset_dialog();
            return true;
        }
        let path = if typed {
            expand(self.value("localPath"), |key| std::env::var(key).ok())
        } else {
            let Some(path) = id[5..]
                .parse::<usize>()
                .ok()
                .and_then(|i| self.local_stars().get(i))
                .and_then(Value::as_str)
            else {
                return true;
            };
            path.to_owned()
        };
        if !full_path(&path) {
            self.notice = r"Type a full folder path, such as C:\Downloads.".into();
            return true;
        }
        self.reset_dialog();
        self.read_local(&path);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = if cfg!(windows) { r"C:\Inbox" } else { "/Inbox" };

    #[cfg(unix)]
    #[test]
    fn unix_linked_folders_preserve_case_and_backslashes() {
        assert!(!same("/Reports", "/reports"));
        assert!(!same(r"/Reports\Q1", "/Reports/Q1"));
        assert!(same("/Reports/", "/Reports"));
        assert!(!same("/", ""));
    }

    fn desktop() -> Sites {
        Sites {
            hello: json!({"hostKind":"windows","capabilities":["folderPicker","sites"]}),
            site: json!({"id":"nas","localFolder":BASE,"remoteFolder":"/pub"}),
            two: true,
            ..Default::default()
        }
    }

    #[test]
    fn quoted_input_expands_once_and_keeps_unknown_names() {
        let path = expand(r#"  "%HOME%\%MISSING%\%SUB%"  "#, |k| match k {
            "HOME" => Some(r"C:\Users\A B".into()),
            "SUB" => Some("%HOME%".into()),
            _ => None,
        });
        assert_eq!(path, r"C:\Users\A B\%MISSING%\%HOME%");
        let mut s = desktop();
        assert!(s.local_navigation_action("localPath"));
        s.fields[0].field.field_mut().set_text("relative");
        assert!(s.local_dialog_action("submit"));
        assert!(s.modal() && s.local_rx.is_none() && s.queue.is_empty());
    }

    #[test]
    fn link_is_case_sensitive_and_only_maps_safe_descendants() {
        assert_eq!(linked_folder(BASE, "/pub/", "/pub").as_deref(), Some(BASE));
        let child = Path::new(BASE).join("猫").join("2026");
        assert_eq!(
            linked_folder(BASE, "/", "/猫/2026").as_deref(),
            child.to_str()
        );
        for path in [
            "/public",
            "/Pub",
            "/pub/..",
            "/pub/x.",
            "/pub/C:",
            "/pub/aux.txt",
            "/pub/x ",
            "/pub/a\\b",
            "/pub/x:stream",
            "/pub/COM1",
        ] {
            assert!(linked_folder(BASE, "/pub", path).is_none(), "{path}");
        }
    }

    #[test]
    fn preferences_round_trip_without_overwriting_other_ui_state() {
        let mut s = desktop();
        s.local_navigation_action("two");
        s.local_navigation_action("localLink");
        s.local.ready = true;
        for i in 0..22 {
            s.local.path = format!("{BASE}/{i}");
            s.local_navigation_action("localStar");
        }
        assert_eq!(s.local_stars().len(), 20);
        assert_eq!(s.local_stars()[0], format!("{BASE}/21"));
        s.local.path = format!("{BASE}/21/").to_lowercase();
        assert!(s.local_starred());
        s.local_navigation_action("localStar");
        let mut ui = json!({"theme":"dark"});
        s.save_local_navigation(&mut ui);
        assert_eq!(ui["theme"], "dark");
        let mut restored = desktop();
        restored.restore_local_navigation(&ui, "");
        restored.apply_pane_choice();
        assert!(restored.two && !restored.local_linked());
        assert_eq!(restored.local_stars(), s.local_stars());
        assert_eq!(restored.local_stars().len(), 19);
        restored.local_navigation_action("one");
        restored.save_local_navigation(&mut ui);
        assert_eq!(ui["sitesTwoPanes"], false);
    }

    #[test]
    fn managed_host_cannot_read_stars_or_submit_a_stale_local_dialog() {
        let mut s = desktop();
        s.restore_local_navigation(&json!({"localStarredFolders":[BASE]}), "");
        s.local_navigation_action("localStars");
        s.hello["managed"] = json!(true);
        s.remote.ready = true;
        s.remote.path = "/pub".into();
        s.follow_local();
        assert!(s.local_stars().is_empty());
        assert!(s.local_dialog_action("star:0"));
        assert!(
            !s.modal() && !s.local_follow_pending() && s.local_rx.is_none() && s.queue.is_empty()
        );
    }

    #[test]
    fn late_probe_cannot_replace_a_second_remote_or_new_listing() {
        for second in [true, false] {
            let mut s = desktop();
            s.remote.ready = true;
            s.remote.path = "/pub".into();
            s.local_nav.followed = Some((identity(&s.site), s.remote.path.clone()));
            let (tx, rx) = mpsc::channel();
            s.local_nav.probe = Some(rx);
            tx.send(Some(BASE.into())).unwrap();
            if second {
                s.second.site = json!({"id":"other"});
            } else {
                s.remote.path = "/pub/new".into();
            }
            assert!(s.poll_local_follow());
            assert!(s.local_rx.is_none() && !s.local_follow_pending());
        }
    }
}

//! Host-owned history, folder choices and free space. Never probe the client filesystem.
use super::*;

const PAGE: usize = 6;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    Route(usize),
    Recent,
    Folders,
}

#[derive(Default)]
pub(super) struct Choices {
    pub(super) menu: Option<Menu>,
    page: usize,
    pub(super) recent: Vec<String>,
    favorites: Vec<(String, String)>,
    recent_dirs: Vec<String>,
    pub(super) pending: Option<String>,
    pub(super) space_due: Option<Instant>,
    pub(super) measured: Option<(String, Value)>,
    pub(super) needed: Option<u64>,
    disabled: bool,
    folders_by_category: HashMap<String, String>,
    custom: Vec<Value>,
    pub(super) metadata_name: Option<String>,
    pub(super) category_folder: Option<String>,
}

impl Choices {
    pub(super) fn is_favorite(&self, path: Option<&str>) -> bool {
        path.is_some_and(|p| self.favorites.iter().any(|(_, f)| f == p))
    }
    pub(super) fn load(&mut self, settings: &Value) {
        let mut changed = false;
        if let Some(enabled) = settings["useCategoryFolders"].as_bool() {
            self.disabled = !enabled;
        }
        if let Some(folders) = settings["categoryFolders"].as_object() {
            self.folders_by_category = folders
                .iter()
                .filter_map(|(id, folder)| {
                    Some((id.to_ascii_lowercase(), folder.as_str()?.trim().to_owned()))
                })
                .collect();
        }
        if let Some(custom) = settings["customCategories"].as_array() {
            self.custom.clone_from(custom);
        }
        if let Some(urls) = settings["recentUrls"].as_array() {
            let recent: Vec<_> = urls
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|url| address(url).is_ok() && !embedded_credentials(url))
                .take(20)
                .map(str::to_owned)
                .collect();
            changed |= self.menu == Some(Menu::Recent) && self.recent != recent;
            self.recent = recent;
        }
        if let Some(saved) = settings["favoriteFolders"].as_array() {
            let favorites: Vec<_> = saved
                .iter()
                .filter_map(|entry| {
                    let path = entry["path"].as_str()?.trim();
                    if path.is_empty() {
                        return None;
                    }
                    let name = entry["name"]
                        .as_str()
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                        .unwrap_or("Favorite");
                    Some((name.to_owned(), path.to_owned()))
                })
                .collect();
            changed |= self.menu == Some(Menu::Folders) && self.favorites != favorites;
            self.favorites = favorites;
        }
        if let Some(dirs) = settings["recentDestinationDirectories"].as_array() {
            let recent_dirs: Vec<_> = dirs
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect();
            changed |= self.menu == Some(Menu::Folders) && self.recent_dirs != recent_dirs;
            self.recent_dirs = recent_dirs;
        }
        if changed {
            // Never let an old index choose a different item after a settings update.
            self.menu = None;
        }
    }
    fn folders(&self) -> impl Iterator<Item = (&str, &str)> {
        let saved = self.favorites.iter().map(|(n, p)| (n.as_str(), p.as_str()));
        let recent = self
            .recent_dirs
            .iter()
            .filter(|p| !self.favorites.iter().any(|(_, f)| f == *p))
            .map(|p| ("Recent", p.as_str()));
        saved.chain(recent)
    }
    fn len(&self, menu: Menu) -> usize {
        match menu {
            Menu::Route(_) => 2,
            Menu::Recent => self.recent.len(),
            Menu::Folders => self.folders().count(),
        }
    }
}

pub(super) fn size(n: u64) -> String {
    let mut value = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] {
        if value < 1024. {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.;
    }
    format!("{value:.1} EiB")
}

pub(super) fn space_text(row: &Value, needed: Option<u64>) -> (String, bool) {
    if row["insideContainer"] == true {
        return (
            "Not mounted — files will be lost on container rebuild".into(),
            true,
        );
    }
    let Some(free) = row["freeBytes"].as_u64() else {
        return ("Free space unknown".into(), false);
    };
    if let Some(n) = needed.filter(|&n| n > free) {
        return (
            format!("Not enough space: {} needed, {} free", size(n), size(free)),
            true,
        );
    }
    let total = row["totalBytes"]
        .as_u64()
        .map(|n| format!(" of {}", size(n)))
        .unwrap_or_default();
    (format!("{} free{total}", size(free)), false)
}

impl Add {
    fn category_folder(&self) -> Option<&str> {
        if self.choices.disabled {
            return None;
        }
        let id = if self.category != 0 {
            self.categories[self.category].0.as_str()
        } else {
            // In automatic batch mode the Host resolves each file independently.
            if !self.single() {
                return None;
            }
            let name = self
                .value(NAME)
                .or(self.choices.metadata_name.as_deref())
                .unwrap_or(address(&self.rows[0].url).ok()?.1);
            let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
            if let Some(id) = self.choices.custom.iter().find_map(|c| {
                c["extensions"]
                    .as_array()?
                    .iter()
                    .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(ext)))
                    .then(|| c["id"].as_str())
                    .flatten()
            }) {
                id
            } else {
                // Use the sidebar's FileCategories fallback for a name with no explicit ID.
                let file = json!({"fileName":name});
                return self
                    .choices
                    .folders_by_category
                    .iter()
                    .find_map(|(id, folder)| {
                        (!folder.is_empty()
                            && crate::filters::matches(&file, &format!("cat:{id}"), ""))
                        .then_some(folder.as_str())
                    });
            }
        };
        self.choices
            .custom
            .iter()
            .find(|c| c["id"] == id)
            .and_then(|c| c["destinationDirectory"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.choices
                    .folders_by_category
                    .get(&id.to_ascii_lowercase())
                    .map(String::as_str)
                    .filter(|s| !s.is_empty())
            })
    }
    pub(super) fn refresh_category_folder(&mut self) {
        let folder = self.category_folder().map(str::to_owned);
        if folder == self.choices.category_folder {
            return;
        }
        self.choices.category_folder = folder;
        if self.value(DEST).is_none() && !self.single_folder {
            self.choices.measured = None;
            self.choices.space_due =
                (self.managed.is_none() && self.space_path().is_some()).then(Instant::now);
        }
    }
    pub(super) fn space_path(&self) -> Option<&str> {
        self.destination()
            .filter(|path| !path.contains("://") && !path.chars().any(char::is_control))
    }
    pub(super) fn measure_space(&mut self) -> Option<(String, Value)> {
        self.choices.space_due = None;
        let path = self.space_path()?.to_owned();
        if let Some(pending) = &self.choices.pending {
            if pending != &path {
                self.choices.space_due = Some(Instant::now());
            }
            return None;
        }
        self.choices.pending = Some(path.clone());
        Some(("folders.space".into(), json!({"paths":[path]})))
    }
    pub(super) fn space_reply(&mut self, payload: &Value) {
        let Some(path) = self.choices.pending.take() else {
            return;
        };
        if self.space_path() != Some(path.as_str()) {
            return;
        }
        let row = payload["folders"]
            .as_array()
            .filter(|_| payload["ok"] == true)
            .and_then(|rows| {
                rows.iter()
                    .find(|r| r["path"].as_str() == Some(path.as_str()))
            })
            .cloned()
            .unwrap_or_default();
        self.choices.measured = Some((path, row));
    }
    pub(super) fn draw_space(&self, ui: &mut Form<'_, '_>, r: Rect) {
        let Some(path) = self.space_path() else {
            return;
        };
        if self.choices.pending.is_some() {
            ui.label(
                Rect::new(r.x + 130., r.y, r.w - 130., r.h),
                "Checking free space…",
            );
            return;
        }
        if let Some((p, row)) = &self.choices.measured
            && p == path
        {
            let (text, problem) = space_text(
                row,
                if self.rows.len() == 1 {
                    self.single_needed()
                } else {
                    self.choices.needed
                },
            );
            let prefix = if self.destination().is_none() {
                "Default: "
            } else {
                ""
            };
            ui.p.text(
                Face::Ui,
                12.,
                r.x + 127.,
                r.cy(),
                &format!("{prefix}{text}"),
                if problem { ui.pal.warn } else { ui.pal.muted },
                r.w - 251.,
            );
        }
        let button = Rect::new(r.right() - 118., r.y, 118., r.h);
        ui.p.text_center(
            Face::Semibold,
            12.,
            button,
            "Check free space",
            ui.pal.accent,
        );
        ui.register(button, "add.space");
    }

    fn choice_count(&self, menu: Menu) -> usize {
        if let Menu::Route(i) = menu
            && self
                .rows
                .get(i)
                .is_some_and(|r| r.is_cached() || r.only_if_cached)
        {
            3
        } else {
            self.choices.len(menu)
        }
    }

    fn close_choices(&mut self, menu: Menu) {
        self.choices.menu = None;
        if let Menu::Route(i) = menu {
            self.control = Some(format!("add.route.{i}"));
            self.tab_order.clear();
            return;
        }
        self.control = Some(
            if menu == Menu::Recent {
                "add.recent"
            } else {
                "add.favorites"
            }
            .into(),
        );
        self.tab_order.clear();
    }
    pub(super) fn choice_action(&mut self, id: &str) -> Option<(String, Value)> {
        let Some(menu) = self.choices.menu else {
            let menu = match id {
                _ if id.starts_with("add.route.") => {
                    let i = id.strip_prefix("add.route.")?.parse().ok()?;
                    if !self.can_route(i) {
                        return None;
                    }
                    Menu::Route(i)
                }
                "add.recent" if !self.choices.recent.is_empty() => Menu::Recent,
                "add.favorites" => Menu::Folders,
                _ => return None,
            };
            self.choices.menu = Some(menu);
            self.choices.page = 0;
            self.caret = None;
            self.close_rect = Rect::default();
            self.tab_order.clear();
            self.control = Some(
                if matches!(menu, Menu::Route(i) if self.rows[i].only_if_cached) {
                    "add.choice.2"
                } else if matches!(menu, Menu::Route(i) if self.rows[i].via.remote()) {
                    "add.choice.1"
                } else if self.choices.len(menu) == 0 {
                    "add.choiceBack"
                } else {
                    "add.choice.0"
                }
                .into(),
            );
            return None;
        };
        let len = self.choice_count(menu);
        match id {
            "add.choiceBack" => {
                self.close_choices(menu);
                return self.action("add.next");
            }
            "add.remember" if menu == Menu::Folders => self.remember = !self.remember,
            "add.choiceNext" | "add.choicePrev" => {
                if id == "add.choiceNext" && (self.choices.page + 1) * PAGE < len {
                    self.choices.page += 1;
                }
                if id == "add.choicePrev" {
                    self.choices.page = self.choices.page.saturating_sub(1);
                }
                self.control = Some(format!("add.choice.{}", self.choices.page * PAGE));
            }
            _ => {
                let index = id.strip_prefix("add.choice.")?.parse::<usize>().ok()?;
                if index >= len || index / PAGE != self.choices.page {
                    return None;
                }
                match menu {
                    Menu::Route(i) => {
                        self.close_choices(menu);
                        if !self.can_route(i) || self.refused {
                            return None;
                        }
                        if self.rows.len() == 1 && self.rows[i].via.remote() != (index != 0) {
                            self.invalidate();
                        }
                        let row = &mut self.rows[i];
                        row.via = match (row.ordinary_link, index) {
                            (true, 0) => Route::Direct,
                            (true, _) => Route::TorBoxWeb,
                            (false, 0) => Route::LocalMagnet,
                            (false, _) => Route::Torrent,
                        };
                        row.provider_chosen = row.via == Route::Torrent;
                        row.only_if_cached = index == 2;
                        row.label = format!("Link {} · {}", i + 1, row.via.name());
                        self.notice.clear();
                    }
                    Menu::Recent => {
                        let url = self.choices.recent[index].clone();
                        self.close_choices(menu);
                        self.set_links(&url);
                        return self.action("add.next");
                    }
                    Menu::Folders => {
                        let path = self.choices.folders().nth(index)?.1.to_owned();
                        self.close_choices(menu);
                        self.fields[DEST].field.field_mut().set_text(&path);
                        self.notice.clear();
                        self.choices.measured = None;
                        return self.measure_space();
                    }
                }
            }
        }
        None
    }
    pub(super) fn choice_event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        cx.set_ime_focus(None);
        match event {
            Event::Key(k) => {
                match &k.name {
                    Some(KeyName::Escape) => self.pending_action = Some("add.choiceBack".into()),
                    Some(KeyName::Tab | KeyName::Up | KeyName::Down) => {
                        let backwards = k.name == Some(KeyName::Up)
                            || (k.name == Some(KeyName::Tab) && k.mods.shift);
                        if let Some(target) = self.tab_target(backwards) {
                            self.focus(cx, target);
                        }
                    }
                    Some(name) => {
                        self.activate_key(name, k.repeat);
                    }
                    _ => {}
                }
                cx.request_redraw_all();
                true
            }
            Event::Wheel { dy, .. } => {
                if *dy != 0. {
                    self.pending_action = Some(
                        if *dy > 0. {
                            "add.choicePrev"
                        } else {
                            "add.choiceNext"
                        }
                        .into(),
                    );
                }
                true
            }
            Event::Text(_) => true,
            // Keep pointer activation in the shell's press/release hit map.
            _ => false,
        }
    }
    pub(super) fn draw_choices(&mut self, ui: &mut Form<'_, '_>, panel: Rect, menu: Menu) {
        let x = panel.x + 20.;
        let w = panel.w - 40.;
        let y = panel.y;
        let recent = menu == Menu::Recent;
        let route = if let Menu::Route(i) = menu {
            self.rows.get(i)
        } else {
            None
        };
        let title = if route.is_some() {
            "Download with"
        } else if recent {
            "Recent URLs"
        } else {
            "Favorite and recent folders"
        };
        ui.p.text(
            Face::Semibold,
            16.,
            x,
            y + 28.,
            &format!("{title} · {}", self.target_name()),
            ui.pal.text,
            w,
        );
        ui.label(Rect::new(x,y+44.,w,22.),if let Some(row) = route {
            if row.ordinary_link {"TorBox receives the full URL and query when you start or queue. It may reject the link."}
            else {"On this PC, peers see your IP address. Choose files when the magnet is ready."}
        } else if recent {
            if self.managed.is_some() {"Replace the current links. Only Check, Start or Queue sends the full URL."}
            else {"Replace the current links. Queries are hidden here; the full URL will be inserted."}
        }else{"Choose a destination and check free space on the selected Host."});
        let first = self.choices.page * PAGE;
        let len = self.choice_count(menu);
        let h = ((panel.h - 155.) / PAGE as f32).min(54.);
        if len == 0 {
            ui.label(
                Rect::new(x, y + 80., w, 30.),
                "No saved folders on this Host.",
            );
        }
        for i in first..(first + PAGE).min(len) {
            let id = format!("add.choice.{i}");
            let r = Rect::new(x, y + 76. + h * (i - first) as f32, w, h - 5.);
            let active = self.control.as_deref() == Some(&id);
            ui.p.frame(
                r,
                5.,
                if active { ui.pal.on } else { ui.pal.field },
                if active && crate::feedback::keyboard() {
                    ui.pal.accent
                } else {
                    ui.pal.line
                },
            );
            let label = if let Some(row) = route {
                let name = [
                    "This PC · direct only",
                    "TorBox",
                    "TorBox if cached · refuse an uncached fetch",
                ][i];
                let current = if row.only_if_cached {
                    2
                } else {
                    usize::from(row.via.remote())
                };
                if i == current {
                    format!("{name}  ✓")
                } else {
                    name.to_owned()
                }
            } else if recent {
                let url = &self.choices.recent[i];
                let end = url.find(['?', '#']).unwrap_or(url.len());
                format!(
                    "{}. {}{}",
                    i + 1,
                    &url[..end],
                    if end < url.len() { " …" } else { "" }
                )
            } else {
                let (name, path) = self.choices.folders().nth(i).unwrap();
                format!("{name} · {path}")
            };
            ui.p.text(
                Face::Ui,
                13.,
                r.x + 12.,
                r.cy(),
                &label,
                ui.pal.text,
                r.w - 24.,
            );
            ui.register(r, &id);
        }
        let bottom = panel.bottom() - 51.;
        if menu == Menu::Folders {
            ui.check(
                Rect::new(x, bottom, 245., 30.),
                "add.remember",
                "Use this folder next time too",
                self.remember,
            );
        }
        if len > PAGE {
            ui.label(
                Rect::new(x + w - 360., bottom, 100., 30.),
                &format!("{}–{} of {len}", first + 1, (first + PAGE).min(len)),
            );
            if first > 0 {
                ui.button(
                    Rect::new(x + w - 260., bottom, 84., 30.),
                    "add.choicePrev",
                    "Previous",
                    false,
                );
            }
            if first + PAGE < len {
                ui.button(
                    Rect::new(x + w - 168., bottom, 72., 30.),
                    "add.choiceNext",
                    "Next",
                    false,
                );
            }
        }
        ui.button(
            Rect::new(x + w - 88., bottom, 88., 30.),
            "add.choiceBack",
            "Back",
            false,
        );
        self.tab_order = std::mem::take(&mut ui.order);
        if let Some(id) = &self.control
            && crate::feedback::keyboard()
            && !id.starts_with("add.choice.")
            && let Some((_, r)) = self
                .tab_order
                .iter()
                .find(|(t, _)| matches!(t,Target::Control(name) if name==id))
        {
            ui.p.fill(Rect::new(r.x, r.bottom() + 2., r.w, 2.), ui.pal.accent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_is_bounded_and_choosing_a_managed_url_never_probes() {
        let mut add = Add::default();
        add.set_managed("Office NAS");
        let mut urls = vec!["https://user:private@example.org/file".to_owned()];
        urls.extend((0..22).map(|i| format!("https://example.org/{i}?sig=secret")));
        add.reply("jobs.snapshot", &json!({"settings":{"recentUrls":urls}}));
        assert_eq!(add.choices.recent.len(), 20);
        add.action("add.recent");
        add.action("add.choiceNext");
        assert!(add.action("add.choice.6").is_none());
        assert_eq!(add.input_text(), "https://example.org/6?sig=secret");
        assert!(add.choices.menu.is_none());
        assert!(add.action("add.next").is_none());
        assert_eq!(add.action("add.check").unwrap().0, "file.metadata");
    }

    #[test]
    fn host_settings_and_path_matching_prevent_stale_free_space() {
        let mut add = Add::default();
        add.reply(
            "jobs.snapshot",
            &json!({"settings":{
                "favoriteFolders":[{"name":"Office","path":"/data/office"}],
                "recentDestinationDirectories":["/data/office","/data/home"]
            }}),
        );
        assert_eq!(add.choices.folders().count(), 2);
        add.action("add.favorites");
        add.action("add.remember");
        let (kind, body) = add.action("add.choice.0").unwrap();
        assert_eq!(kind, "folders.space");
        assert_eq!(body, json!({"paths":["/data/office"]}));
        add.action("add.favorites");
        assert!(add.action("add.choice.1").is_none());
        add.reply(
            "folders.spaceResult",
            &json!({"ok":true,"folders":[{"path":"/data/office","freeBytes":0}]}),
        );
        assert!(add.choices.measured.is_none());
        assert_eq!(
            add.action("add.next").unwrap().1,
            json!({"paths":["/data/home"]})
        );
        add.reply(
            "folders.space",
            &json!({"ok":true,"folders":[{"path":"/data/home","freeBytes":123}]}),
        );
        let (_, row) = add.choices.measured.as_ref().unwrap();
        assert!(space_text(row, Some(124)).1);
        assert!(!space_text(row, Some(123)).1);
        assert!(space_text(&json!({"insideContainer":true,"freeBytes":999}), None).1);
        add.set_links("https://example.org/file");
        let (_, request) = add.action("add.start").unwrap();
        assert_eq!(request["destinationDirectory"], "/data/home");
        assert_eq!(request["rememberDestination"], true);
    }

    #[test]
    fn cancel_check_drops_late_results_and_requires_explicit_managed_retry() {
        let mut add = Add::default();
        add.set_managed("Office NAS");
        add.set_links("https://example.org/file?sig=private");
        add.action("add.check").unwrap();
        assert!(add.action("add.cancelCheck").is_none());
        add.reply(
            "file.metadataResult",
            &json!({"ok":true,"fileName":"obsolete","totalBytes":42,"addRefused":true}),
        );
        assert!(!add.refused && add.choices.needed.is_none() && !add.preview.contains("obsolete"));
        assert!(add.action("add.next").is_none());
        assert_eq!(add.action("add.check").unwrap().0, "file.metadata");
    }

    #[test]
    fn duplicate_keyboard_action_returns_current_id_without_starting_download() {
        let mut add = Add::default();
        add.set_links("https://example.org/file");
        add.update_jobs(&[json!({"url":"https://EXAMPLE.org/file","id":"existing"})]);
        let action = "add.selectExisting".to_owned();
        add.control = Some(action.clone());
        add.tab_order
            .push((Target::Control(action), Rect::default()));
        assert!(add.activate_key(&KeyName::Enter, false));
        assert_eq!(add.take_action().as_deref(), Some("add.selectExisting"));
        assert_eq!(add.existing_id(), Some("existing"));
        assert!(add.submission.is_none());
        add.update_jobs(&[]);
        assert!(add.existing_id().is_none());
    }
}

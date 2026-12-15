//! All remotes. A row is bound to the endpoint painted, never its list index.
use super::*;
use mdshared_ui::{
    host::Button,
    menu::Item,
    submenu::{Cascade, Node, Outcome},
};

#[derive(Default)]
pub(super) struct Home {
    pub(super) address: Option<Editor>,
    pub(super) focused: bool,
    pub(super) rows: Vec<(Rect, Value)>,
    selected: Option<Value>,
    initialized: bool,
    menu: Option<Cascade<&'static str>>,
    menu_bar: crate::menu_bar::MenuBar,
    pub(super) reviewing: bool,
}

fn same(a: &Value, b: &Value) -> bool {
    !text(a, "id").is_empty()
        && a["id"] == b["id"]
        && a["unsaved"] == b["unsaved"]
        && name(a) == name(b)
        && identity(a) == identity(b)
}

impl Home {
    pub(super) fn menu_open(&self) -> bool {
        self.menu.is_some() || self.address.as_ref().is_some_and(|e| e.input.menu_open())
    }

    pub(super) fn initial_selection(&mut self, site: &Value) {
        // Bind once, like a click. Never retarget a cleared or stale selection
        // when a refresh replaces the first row.
        if !self.initialized {
            self.initialized = true;
            if !self.focused && self.selected.is_none() {
                self.selected = Some(site.clone());
            }
        }
    }

    pub(super) fn selected(&self, v: &Value) -> bool {
        self.selected.as_ref().is_some_and(|s| same(s, v))
    }

    fn context(&mut self, x: f32, y: f32) {
        let Some(site) = &self.selected else { return };
        let saved = site["unsaved"] != true;
        let mut items = vec![
            Item::new("open", "Open"),
            Item::new("edit", "Edit remote").hint("F2").enabled(saved),
        ];
        if !saved {
            items.push(Item::new("keep", "Remember"));
        }
        items.push(Item::new("test", "Test").enabled(saved));
        if matches!(text(site, "kind"), "ftp" | "webdav" | "s3")
            && site["encrypted"] == true
            && !rows(site, "trustedCertificates").is_empty()
        {
            items.push(Item::new("forgetCertificate", "Forget the certificate"));
        }
        items.push(
            Item::new("remove", if saved { "Remove" } else { "Close" })
                .hint("Delete")
                .sep(),
        );
        self.menu_bar.clear();
        self.menu = Some(Cascade::at(
            items.into_iter().map(Node::new).collect(),
            x,
            y,
        ));
    }
}

pub(super) fn last_used(site: &Value, now: f64) -> Option<String> {
    let stamp = text(site, "lastUsedAt");
    let used = crate::list::timestamp(stamp)?;
    // Compare in the Host timestamp's offset, as displayed in the table.
    let time = stamp.get(11..16)?;
    let hours = stamp.get(11..13)?.parse::<f64>().ok()?;
    let minutes = stamp.get(14..16)?.parse::<f64>().ok()?;
    let start = (used / 60.).floor() * 60. - hours * 3600. - minutes * 60.;
    if (0.0..86400.0).contains(&(now - start)) {
        return Some(format!("Today {time}"));
    }
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if (now - used).abs() < 365. * 86400. {
        let month = stamp.get(5..7)?.parse::<usize>().ok()?;
        let label = months.get(month.checked_sub(1)?)?;
        let day = stamp.get(8..10)?.parse::<u8>().ok()?;
        return Some(format!("{label} {day}"));
    }
    Some(stamp.get(..10)?.to_owned())
}

impl Sites {
    fn home_ready(&self) -> bool {
        self.visible
            && self.id().is_empty()
            && self.enabled()
            && self.status["rclone"] != "missing"
            && !self.modal()
            && self.pending.is_none()
    }

    pub(super) fn home_open(&mut self) {
        if !self.home_ready() {
            return;
        }
        let Some(e) = self.home.address.take() else {
            return;
        };
        self.home.focused = false;
        self.caret = None;
        if e.field.text().trim().is_empty() {
            return;
        }
        // The eight-address review owns the editor until it finishes. In the
        // normal case discard the draft as soon as the wire request is queued.
        self.reset_dialog();
        self.dialog = Dialog::Address;
        self.fields.push(e);
        if !self.setup_action("submit") {
            self.dialog_action("submit");
            self.reset_dialog();
        }
    }

    fn home_run(&mut self, action: &str) {
        self.home.menu = None;
        if !self.home_ready() || self.home.focused {
            return;
        }
        let Some(site) = self.sites.iter().find(|v| self.home.selected(v)).cloned() else {
            self.home.selected = None;
            return;
        };
        self.notice.clear();
        if action == "open" {
            self.check_endpoint(text(&site, "id"));
            return;
        }
        // Borrow the reviewed pane operations without browsing the remote.
        // No previous listing or local selection belongs to this target.
        self.home.reviewing = true;
        self.site = site;
        self.reset_navigation();
        self.remote = Pane::default();
        self.local = Pane::default();
        self.second = Default::default();
        match action {
            "edit" if self.site["unsaved"] != true => {
                self.editing = true;
                self.push("sites.kinds", json!({}));
            }
            "test" => {
                self.setup_action("test");
            }
            "remove" | "keep" | "forgetCertificate" => self.pane_action(action),
            _ => {}
        }
        self.finish_home_review();
    }

    pub(super) fn finish_home_review(&mut self) {
        if self.home.reviewing && !self.modal() && self.pending.is_none() && self.queue.is_empty() {
            self.home.reviewing = false;
            self.site = Value::Null;
        }
    }

    pub(super) fn home_menu(&mut self, p: &mut Painter<'_>, pal: &Palette, workspace: Rect) {
        if !self.home_ready() {
            return;
        }
        if let Some(menu) = &mut self.home.menu {
            crate::menu_bar::apply_glass(menu);
            menu.draw_in(p, pal, workspace);
        } else if self.home.focused
            && let Some(e) = &mut self.home.address
        {
            e.input.draw_menu(p, pal, workspace);
        }
    }

    pub(super) fn home_timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        if self.home_ready()
            && self.home.focused
            && let Some(e) = &mut self.home.address
            && e.field.on_timer(cx, &mut e.input, e.bounds, name).redraw()
        {
            cx.request_redraw_all();
        }
    }

    pub(super) fn home_event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if !self.home_ready() || matches!(event, Event::Focus(false)) {
            self.home.menu = None;
            self.home.focused = false;
            self.home.selected = None;
            return false;
        }
        if let Some(menu) = &mut self.home.menu {
            if self.home.menu_bar.event(menu, event) {
                cx.request_redraw_all();
                return true;
            }
            let result = match event {
                Event::PointerMove { x, y } => {
                    menu.pointer(*x, *y, std::time::Instant::now());
                    Outcome::Nothing
                }
                Event::Press {
                    button: Button::Left,
                    x,
                    y,
                    ..
                } => menu.click(*x, *y),
                Event::Press { .. } => Outcome::Close,
                Event::Key(k) => k
                    .name
                    .as_ref()
                    .map_or(Outcome::Ignored, |key| menu.key(key)),
                Event::Wheel { dy, .. } => {
                    menu.wheel(self.pointer.0, self.pointer.1, *dy);
                    Outcome::Nothing
                }
                Event::Release { .. } | Event::Text(_) | Event::MenuKey { .. } => Outcome::Nothing,
                _ => return false,
            };
            match result {
                Outcome::Chosen(action) => self.home_run(action),
                Outcome::Close | Outcome::Outside => self.home.menu = None,
                _ => {}
            }
            return true;
        }
        if let Event::Key(k) = event
            && k.name == Some(KeyName::Tab)
        {
            if let Some(e) = &mut self.home.address {
                e.input.close_menu();
            }
            self.home.focused = !self.home.focused || self.sites.is_empty();
            self.home.selected = (!self.home.focused)
                .then(|| self.sites[self.home_scroll.min(self.sites.len() - 1)].clone());
            return true;
        }
        if let Some(e) = &mut self.home.address
            && e.bounds.w > 0.
        {
            if self.home.focused {
                cx.set_ime_focus(self.caret);
                if let Event::Key(k) = event {
                    if k.name == Some(KeyName::Escape) {
                        if !e.input.close_menu() {
                            self.home.focused = false;
                        }
                        return true;
                    }
                    if k.name == Some(KeyName::Enter) && !k.repeat && !e.input.menu_open() {
                        self.home_open();
                        return true;
                    }
                }
            }
            let outcome =
                e.input
                    .framed_event(cx, &mut e.field, e.bounds, self.home.focused, event);
            if outcome.taken() {
                self.home.focused = true;
                self.home.selected = None;
                if outcome == FieldOutcome::Edited {
                    self.notice.clear();
                }
                return true;
            }
            if matches!(event, Event::Press { .. }) {
                self.home.focused = false;
            }
            if self.home.focused && matches!(event, Event::Key(_) | Event::Text(_)) {
                return true;
            }
        }
        if let Event::Press {
            button,
            x,
            y,
            clicks,
        } = event
        {
            let row = self.home.rows.iter().find(|(r, _)| r.contains(*x, *y));
            let double = *clicks == 2 && row.is_some_and(|(_, v)| self.home.selected(v));
            self.home.selected = row.map(|(_, v)| v.clone());
            if row.is_none() {
                return false;
            }
            match button {
                Button::Right => self.home.context(*x, *y),
                Button::Left if double => self.home_run("open"),
                _ => {}
            }
            return true;
        }
        let Some(i) = self.sites.iter().position(|v| self.home.selected(v)) else {
            return false;
        };
        match event {
            Event::MenuKey { repeat: false, .. } => {}
            Event::Key(k) if !k.mods.ctrl && !k.mods.alt => match k.name {
                Some(KeyName::F(10)) if k.mods.shift && !k.repeat => {}
                Some(KeyName::Up | KeyName::Down) => {
                    let n = self.home.rows.len().max(1);
                    let j = if k.name == Some(KeyName::Up) {
                        i.saturating_sub(1)
                    } else {
                        (i + 1).min(self.sites.len() - 1)
                    };
                    self.home.selected = Some(self.sites[j].clone());
                    self.home_scroll = self.home_scroll.min(j).max((j + 1).saturating_sub(n));
                    return true;
                }
                Some(KeyName::Enter | KeyName::F(2) | KeyName::Delete)
                    if !k.repeat && !k.mods.shift =>
                {
                    self.home_run(match k.name {
                        Some(KeyName::Enter) => "open",
                        Some(KeyName::F(2)) => "edit",
                        _ => "remove",
                    });
                    return true;
                }
                _ => return false,
            },
            _ => return false,
        }
        if let Some((row, _)) = self.home.rows.iter().find(|(_, v)| self.home.selected(v)) {
            self.home.context(row.x + 20., row.cy());
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Sites {
        let site = json!({"id":"a","name":"NAS","kind":"sftp","host":"example.test"});
        let mut s = Sites {
            visible: true,
            hello: json!({"capabilities":["sites"]}),
            sites: vec![site.clone()],
            ..Default::default()
        };
        s.home.selected = Some(site);
        s
    }

    #[test]
    fn initial_row_is_not_rebound_after_refresh_or_deselection() {
        let mut s = home();
        s.home = Home::default();
        s.home.initial_selection(&s.sites[0]);
        assert!(s.home.selected(&s.sites[0]));
        s.sites[0]["host"] = json!("replacement.test");
        s.home.initial_selection(&s.sites[0]);
        s.home_run("open");
        assert!(s.next_command().is_none());
        s.home.initial_selection(&s.sites[0]);
        assert!(!s.home.selected(&s.sites[0]));
    }

    #[test]
    fn last_used_rolls_over_at_host_midnight() {
        let site = json!({"lastUsedAt":"2026-12-02T23:59:30.123+03:00"});
        let midnight = crate::list::timestamp("2026-12-02T21:00:00Z").unwrap();
        assert_eq!(
            last_used(&site, midnight - 1.).as_deref(),
            Some("Today 23:59")
        );
        assert_eq!(last_used(&site, midnight).as_deref(), Some("Dec 2"));
    }

    #[test]
    fn inline_open_uses_room_review_and_redacts_pending() {
        for full in [false, true] {
            let mut s = home();
            if full {
                s.sites
                    .extend((0..8).map(|i| json!({"id":i.to_string(),"unsaved":true})));
            }
            s.home.address = Some(Editor::new("address", "Address", " sftp://example.test "));
            s.home_open();
            let (cmd, body) = s.next_command().unwrap();
            assert!(s.home.address.is_none());
            if full {
                assert_eq!(cmd, "sites.transfer.list");
                assert!(s.dialog == Dialog::Address);
            } else {
                assert_eq!(cmd, "sites.openOnce");
                assert_eq!(body["address"], "sftp://example.test");
                assert!(s.pending.unwrap().1.is_null());
            }
        }
    }

    #[test]
    fn stale_selection_cannot_retarget_a_review() {
        let mut s = home();
        s.sites[0]["host"] = json!("replacement.test");
        s.home_run("remove");
        assert!(!s.modal() && s.next_command().is_none());
        s.home.selected = Some(s.sites[0].clone());
        s.home_run("remove");
        assert_eq!(s.confirm.as_ref().unwrap().cmd.0, "sites.remove");
        assert!(s.next_command().is_none());
        s.action("sites.cancel");
        assert!(s.id().is_empty());
    }

    #[test]
    fn edit_and_test_are_saved_only_and_do_not_browse() {
        for (action, command) in [("edit", "sites.kinds"), ("test", "sites.test")] {
            let mut s = home();
            s.sites[0]["unsaved"] = json!(true);
            s.home.selected = Some(s.sites[0].clone());
            s.home_run(action);
            assert!(s.next_command().is_none());
            let mut s = home();
            s.home_run(action);
            assert_eq!(s.next_command().unwrap().0, command);
            assert!(s.queue.is_empty());
        }
    }
}

use super::*;
use std::io::Read;

impl Editor {
    fn cancel_input(&mut self) -> bool {
        self.input.cancel() | self.field.cancel_press() | self.field.field_mut().set_preedit(None)
    }

    pub(super) fn new(key: &str, label: &str, value: &str) -> Self {
        let mut field = FramedField::new();
        field.set_escape_clears(false);
        if matches!(
            key,
            "password" | "keyPassphrase" | "clientSecret" | "token" | "address"
        ) {
            field.field_mut().set_secret(true)
        }
        field.field_mut().set_text(value);
        Self {
            key: key.into(),
            label: label.into(),
            field,
            input: FieldInput::new(),
            bounds: Rect::default(),
            choices: vec![],
        }
    }
    pub(super) fn advanced(&self) -> bool {
        matches!(
            self.key.as_str(),
            "port"
                | "remoteFolder"
                | "downLimit"
                | "upLimit"
                | "clientId"
                | "clientSecret"
                | "region"
        )
    }
}
impl Sites {
    pub(super) fn single(&mut self, d: Dialog, key: &str, label: &str, value: &str) {
        self.reset_dialog();
        self.dialog = d;
        self.fields.push(Editor::new(key, label, value))
    }
    pub(super) fn value(&self, key: &str) -> &str {
        self.fields
            .iter()
            .find(|e| e.key == key)
            .map(|e| e.field.text())
            .unwrap_or_default()
    }
    pub(super) fn set_field(&mut self, key: &str, value: &str) {
        if let Some(e) = self.fields.iter_mut().find(|e| e.key == key) {
            e.field.field_mut().set_text(value);
        }
    }
    pub(super) fn start_form(&mut self, kind: Value) {
        self.reset_dialog();
        self.dialog = Dialog::Form;
        let site = if self.editing {
            &self.site
        } else {
            &Value::Null
        };
        let mut fields = vec![Editor::new("name", "Remote name", name(site))];
        for field in rows(&kind, "fields").iter().filter_map(Value::as_str) {
            let label = match field {
                "host" => "Server",
                "port" => "Port",
                "user" => kind["userLabel"].as_str().unwrap_or("User name"),
                "password" => kind["passwordLabel"].as_str().unwrap_or("Password"),
                "url" => "Server URL",
                "tls" => "Encryption",
                "vendor" => "Server type",
                "provider" => "Provider",
                "endpoint" => "Endpoint",
                "region" => "Region",
                "key" => {
                    let mut auth = Editor::new(
                        "authMethod",
                        "Sign in with",
                        site["authMethod"].as_str().unwrap_or("password"),
                    );
                    auth.choices = vec![
                        json!({"value":"password","title":"Password"}),
                        json!({"value":"key","title":"Key file"}),
                    ];
                    fields.insert(fields.len() - 1, auth);
                    fields.push(Editor::new("key", "Private key file on this PC", ""));
                    fields.push(Editor::new("keyPassphrase", "Key passphrase", ""));
                    continue;
                }
                "signIn" => {
                    fields.push(Editor::new("clientId", "Client ID", text(site, "clientId")));
                    fields.push(Editor::new("clientSecret", "Client secret", ""));
                    continue;
                }
                _ => continue,
            };
            let choices = rows(&kind["choices"], field);
            let initial = match field {
                "port" => site["port"]
                    .as_u64()
                    .unwrap_or_else(|| num(&kind, "defaultPort") as u64)
                    .to_string(),
                "password" => String::new(),
                _ => site[field]
                    .as_str()
                    .or_else(|| choices.first().and_then(|v| v["value"].as_str()))
                    .unwrap_or("")
                    .into(),
            };
            let mut e = Editor::new(field, label, &initial);
            e.choices = choices.to_vec();
            fields.push(e)
        }
        fields.push(Editor::new(
            "localFolder",
            "Linked folder on this PC",
            text(site, "localFolder"),
        ));
        fields.push(Editor::new(
            "remoteFolder",
            "Starting folder",
            text(site, "remoteFolder"),
        ));
        fields.push(Editor::new(
            "downLimit",
            "Download KB/s · 0 unlimited",
            &num(site, "downLimit").to_string(),
        ));
        fields.push(Editor::new(
            "upLimit",
            "Upload KB/s · 0 unlimited",
            &num(site, "upLimit").to_string(),
        ));
        fields.sort_by_key(Editor::advanced);
        self.fields = fields;
        self.kind = kind;
    }
    pub(super) fn form_indices(&self) -> Vec<usize> {
        let key = self.value("authMethod") == "key";
        self.fields
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                (!e.advanced() || self.advanced)
                    && match e.key.as_str() {
                        "password" => !key,
                        "key" | "keyPassphrase" => key,
                        _ => true,
                    }
            })
            .map(|(i, _)| i)
            .collect()
    }
    pub(super) fn draft(&self) -> Result<Value, &'static str> {
        let key = self.value("authMethod") == "key";
        let mut v = json!({"kind":self.kind["kind"],"ownSignInOnly":true});
        if self.editing {
            v["id"] = self.site["id"].clone()
        }
        for e in &self.fields {
            let k = e.key.as_str();
            let s = e.field.text();
            match k {
                "port" => {
                    v[k] = json!(
                        s.trim()
                            .parse::<u16>()
                            .ok()
                            .filter(|n| *n > 0)
                            .ok_or("Enter a port between 1 and 65535.")?
                    )
                }
                "downLimit" | "upLimit" => {
                    v[k] = json!(
                        s.trim()
                            .parse::<u32>()
                            .map_err(|_| "Enter a speed limit in KB/s or zero.")?
                    )
                }
                "key" if key && !s.trim().is_empty() => {
                    if !self.local_allowed()
                        || !Path::new(s.trim()).is_absolute()
                        || s.trim().starts_with(['\\', '/'])
                    {
                        return Err("Choose a local private key file.");
                    }
                    let mut data = String::new();
                    std::fs::File::open(s.trim())
                        .and_then(|f| f.take(262145).read_to_string(&mut data))
                        .map_err(|_| "Cannot read the private key file.")?;
                    if data.is_empty() || data.len() > 262144 {
                        return Err("The private key file is empty or too large.");
                    }
                    v["privateKey"] = json!(data);
                }
                "key" => {}
                "password" if key => {}
                "keyPassphrase" if !key => {}
                "password" | "keyPassphrase" | "clientSecret" => {
                    if !s.is_empty() {
                        v[k] = json!(s)
                    }
                }
                _ => v[k] = json!(s.trim()),
            }
        }
        if name(&v).is_empty() {
            v["name"] = json!(if !text(&v, "host").is_empty() {
                text(&v, "host")
            } else {
                text(&self.kind, "title")
            });
        }
        Ok(v)
    }
    pub(super) fn draft_failure(&mut self, body: &Value) {
        if body["problem"] == "hostKeyNotAccepted" && self.kind["kind"] == "sftp" {
            if !self.draft_endpoint.take().is_some_and(|(host, port)| {
                self.value("host").trim() == host
                    && self.value("port").trim().parse::<i64>() == Ok(port)
            }) {
                self.notice = "Server changed. Test the new address before reviewing keys.".into();
                return;
            }
            self.review_keys(rows(body, "offeredKeys"), true)
        } else if body["problem"] == "certificateNotTrusted" {
            self.notice = "Save the remote, then review its certificate before signing in.".into()
        }
    }
    pub(super) fn review_keys(&mut self, keys: &[Value], draft: bool) {
        let keys = trust::offered(keys);
        if keys.is_empty()
            || keys.len() > 16
            || (!draft && (self.id().is_empty() || self.site["kind"] != "sftp"))
        {
            self.notice = "Invalid SSH key. Nothing was trusted.".into();
            return;
        }
        let (host, port) = if draft {
            (
                self.value("host").trim(),
                self.value("port").trim().parse::<i64>().unwrap_or(0),
            )
        } else {
            (text(&self.site, "host"), num(&self.site, "port"))
        };
        if host.is_empty() || host.contains(char::is_whitespace) || !(1..=65535).contains(&port) {
            self.notice = "Invalid SSH endpoint. Nothing was trusted.".into();
            return;
        }
        let changed = !draft && (self.changed_key || !rows(&self.site, "hostKeys").is_empty());
        let mut lines = vec![trust::address(host, port)];
        if changed {
            lines.push(
                "Possible impersonation. Verify the change before replacing any keys.".into(),
            );
            for old in rows(&self.site, "hostKeys") {
                lines.push(format!("Previous: {}", text(old, "fingerprint")))
            }
        }
        let body = json!({"id":self.id(),"expectedHost":host,"expectedPort":port});
        self.ask(
            if changed {
                "SSH host key changed!"
            } else {
                "Trust this key?"
            },
            lines,
            if draft {
                "Test only"
            } else if changed {
                "Replace key"
            } else {
                "Trust"
            },
            if draft {
                "draft"
            } else {
                "sites.trustSftpEndpoint"
            },
            body,
        );
        self.bind_review(keys);
    }
    pub(super) fn review_certificate(&mut self, body: &Value) {
        let c = &body["certificate"];
        let fp = text(c, "fingerprint");
        if !matches!(text(&self.site, "kind"), "ftp" | "webdav" | "s3")
            || self.id().is_empty()
            || text(&self.site, "host").trim().is_empty()
            || !(1..=65535).contains(&num(&self.site, "port"))
            || self.site["encrypted"] != true
            || body["trustedBySite"] == true
            || c["trustedBySystem"] == true
            || !c["cannotTrust"].is_null()
            || fp.split(':').count() != 32
            || !fp
                .split(':')
                .all(|b| b.len() == 2 && b.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            self.notice = c["cannotTrust"]
                .as_str()
                .unwrap_or("This certificate cannot be added.")
                .into();
            return;
        }
        self.ask(
            "Trust this certificate?",
            vec![
                trust::address(text(&self.site, "host"), num(&self.site, "port")),
                text(c, "subject").into(),
                if c["selfSigned"] == true {
                    "Itself (a self-signed certificate)".into()
                } else {
                    text(c, "issuer").into()
                },
                format!("{} to {}", text(c, "notBefore"), text(c, "notAfter")),
                fp.into(),
            ],
            "Trust",
            "sites.trust",
            json!({"id":self.id(),"certificateFingerprint":fp}),
        );
        self.bind_review(vec![]);
    }
    pub(super) fn cancel_dialog(&mut self) {
        if self.confirm.as_ref().is_some_and(|c| c.cmd.0 == "draft") {
            self.confirm = None;
            self.dialog = Dialog::Form;
            self.page = 0;
        } else {
            self.reset_dialog()
        }
        self.notice.clear()
    }
    pub(super) fn dialog_action(&mut self, id: &str) {
        if self.dialog == Dialog::SignIn {
            return self.oauth_action(id);
        }
        if self.mutation_action(id) {
            return;
        }
        if self.linked_sync_action(id) {
            return;
        }
        if self.review_action(id) {
            return;
        }
        if id == "prev" {
            self.page = self.page.saturating_sub(1);
            return;
        }
        if id == "forward" {
            self.page = (self.page + 1).min(self.last_page);
            return;
        }
        if self.dialog == Dialog::Confirm && id == "confirm" && self.page == self.last_page {
            let Some(c) = self.confirm.take() else { return };
            let (k, b) = c.cmd;
            if k == "draft" {
                self.dialog = Dialog::Form;
                self.page = 0;
                if self.value("host").trim() == b["expectedHost"]
                    && self.value("port").trim().parse::<i64>().ok() == b["expectedPort"].as_i64()
                {
                    self.submit_setup("retest", b["entries"].clone())
                } else {
                    self.notice =
                        "Server changed. Test the new address before reviewing keys.".into();
                }
            } else {
                self.reset_dialog();
                self.push(&k, b)
            }
            return;
        }
        if self.dialog == Dialog::Conflict
            || self.dialog == Dialog::Copy
            || self.dialog == Dialog::Sync
        {
            self.transfer_action(id);
            return;
        }
        let field = self
            .fields
            .first()
            .map(|e| e.field.text().to_owned())
            .unwrap_or_default();
        let v = field.trim();
        let site = self.id().to_owned();
        match (&self.dialog, id) {
            (Dialog::Kinds, _) => {
                if let Some(k) = id
                    .strip_prefix("kind:")
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|i| self.kinds.get(i))
                    .cloned()
                {
                    self.start_form(k)
                }
            }
            (Dialog::Form, "back") if !self.editing => {
                self.reset_dialog();
                self.dialog = Dialog::Kinds
            }
            (Dialog::Form, "advanced") => {
                self.advanced = !self.advanced;
                self.page = if self.advanced {
                    self.last_page.saturating_add(1)
                } else {
                    0
                }
            }
            (Dialog::Form, "browse") if self.local_allowed() => self.push(
                "host.pickFolder",
                json!({"initialPath":self.value("localFolder")}),
            ),
            (Dialog::Form, _) => {
                if let Some(e) = id
                    .strip_prefix("choice:")
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|i| self.fields.get_mut(i))
                    && !e.choices.is_empty()
                {
                    let i = e
                        .choices
                        .iter()
                        .position(|v| v["value"] == e.field.text())
                        .unwrap_or(0);
                    let next = text(&e.choices[(i + 1) % e.choices.len()], "value");
                    e.field.field_mut().set_text(next);
                    if e.key == "tls" {
                        let implicit = next == "implicit";
                        self.switch_ftp_port(implicit);
                    }
                    self.draft_changed();
                }
            }
            (Dialog::Stars, _) => {
                if let Some(path) = id
                    .strip_prefix("star:")
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|i| rows(&self.site, "stars").get(i))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                {
                    self.reset_dialog();
                    self.browse(&path, false)
                }
            }
            (Dialog::Address, "submit") if !v.is_empty() => {
                self.push("sites.openOnce", json!({"address":v}))
            }
            (Dialog::Password, "submit") if !field.is_empty() => {
                self.push("sites.openOnce", json!({"id":site,"password":field}))
            }
            (Dialog::Keep, "submit") if !v.is_empty() => {
                self.push("sites.keep", json!({"id":site,"name":v}))
            }
            (Dialog::Path, "submit") if v.starts_with('/') => {
                self.reset_dialog();
                self.browse(v, false)
            }
            (_, "submit") => self.notice = "Enter a valid value.".into(),
            _ => {}
        }
    }
    fn field_event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, i: usize, event: &Event) -> bool {
        let e = &mut self.fields[i];
        let result = e
            .input
            .framed_event(cx, &mut e.field, e.bounds, i == self.focus, event);
        if result == FieldOutcome::Focus && i != self.focus {
            if let Some(old) = self.fields.get_mut(self.focus) {
                old.cancel_input();
            }
            self.focus = i;
        } else if result == FieldOutcome::Edited {
            if e.key == "keyPassphrase" {
                self.setup.remove_passphrase = false;
            }
            self.draft_changed();
            self.notice.clear()
        }
        if result.taken() {
            cx.request_redraw_all();
        }
        result.taken()
    }

    fn cancel_inactive_editors(&mut self, event: &Event) -> bool {
        let reset = matches!(
            event,
            Event::Focus(false) | Event::PressLost { .. } | Event::Scale(_)
        );
        let active = self.visible && self.modal() && self.pending.is_none();
        let mut redraw = false;
        for (i, e) in self.fields.iter_mut().enumerate() {
            if reset || !active || i != self.focus || e.bounds.w <= 0. {
                redraw |= e.cancel_input();
            }
        }
        redraw
    }

    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if self.cancel_inactive_editors(event) {
            cx.request_redraw_all();
        }
        if !self.visible {
            return false;
        }
        #[cfg(windows)]
        if matches!(
            event,
            Event::Press { .. } | Event::Focus(false) | Event::PressLost { .. }
        ) || self.modal()
        {
            self.recycle.list_focus = false;
        }
        // A menu can extend over other fields and page controls. Even a wheel
        // at its scroll limit belongs to the menu.
        if self
            .fields
            .get(self.focus)
            .is_some_and(|e| e.input.menu_open())
        {
            cx.set_ime_focus(self.caret);
            return self.field_event(cx, self.focus, event) || matches!(event, Event::Wheel { .. });
        }
        if self.scroll_event(event)
            || self.home_event(cx, event)
            || self.pane_event(cx, event)
            || self.preview_key(event)
        {
            #[cfg(windows)]
            if matches!(event, Event::Key(_) | Event::Text(_)) {
                self.recycle.list_focus = false;
            }
            cx.request_redraw_all();
            return true;
        }
        // A selection survives clicks in the other pane. Only a press in the
        // This PC list gives Delete a target; hovering over it is not focus.
        #[cfg(windows)]
        if !self.modal()
            && self.pending.is_none()
            && self.two
            && !self.has_second()
            && self.local_allowed()
            && self.local.ready
        {
            match event {
                Event::Press {
                    button: mdshared_ui::host::Button::Left,
                    x,
                    y,
                    ..
                } => {
                    let pane = self.regions[1];
                    self.recycle.list_focus =
                        pane.contains(*x, *y) && *y >= pane.y + 113. && *y < pane.bottom() - 32.;
                }
                Event::Key(k) if k.name == Some(KeyName::Tab) => self.recycle.list_focus = false,
                Event::Key(k)
                    if k.name == Some(KeyName::Delete)
                        && self.recycle.list_focus
                        && !k.repeat
                        && !k.mods.ctrl
                        && !k.mods.alt
                        && self.caret.is_none()
                        && self.fields.is_empty()
                        && self.can_delete_local() =>
                {
                    self.recycle_action(if k.mods.shift {
                        "localPermanent"
                    } else {
                        "localDelete"
                    });
                    cx.request_redraw_all();
                    return true;
                }
                _ => {}
            }
        }
        if let Event::PointerMove { x, y } = event {
            let old = self.pointer;
            self.pointer = (*x, *y);
            if !self.modal()
                && (self
                    .regions
                    .iter()
                    .any(|b| b.contains(old.0, old.1) || b.contains(*x, *y))
                    || self.two && (self.regions[1].right()..self.regions[2].x).contains(x))
            {
                cx.request_redraw_all();
            }
        }
        if let Event::Wheel { dy, .. } = event {
            let delta = (-dy / 28.).round() as isize;
            if self.modal() {
                self.page = self
                    .page
                    .saturating_add_signed(delta.signum())
                    .min(self.last_page)
            } else if let Some(i) = self
                .regions
                .iter()
                .position(|r| r.contains(self.pointer.0, self.pointer.1))
            {
                let s = self.row_scroll(i);
                *s = s.saturating_add_signed(delta)
            }
            cx.request_redraw_all();
            return true;
        }
        if !self.modal() || self.pending.is_some() {
            return false;
        }
        if let Event::Key(k) = event
            && k.name == Some(KeyName::Tab)
        {
            let tabs: Vec<_> = self
                .fields
                .iter()
                .enumerate()
                .filter(|(_, e)| e.bounds.w > 0.)
                .map(|(i, _)| i)
                .collect();
            if !tabs.is_empty() {
                let i = tabs.iter().position(|i| *i == self.focus).unwrap_or(0);
                if let Some(old) = self.fields.get_mut(self.focus) {
                    old.cancel_input();
                }
                cx.cancel_ime_composition();
                self.focus = tabs[(i + if k.mods.shift { tabs.len() - 1 } else { 1 }) % tabs.len()];
                cx.request_redraw_all();
                return true;
            }
        }
        cx.set_ime_focus(self.caret);
        for offset in 0..self.fields.len() {
            let i = (self.focus + offset) % self.fields.len();
            if self.fields[i].bounds.w > 0. && self.field_event(cx, i, event) {
                return true;
            }
        }
        false
    }
    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        self.navigation_timer(cx, name);
        self.home_timer(cx, name);
        if self.visible
            && self.modal()
            && self.pending.is_none()
            && let Some(e) = self.fields.get_mut(self.focus)
            && e.bounds.w > 0.
        {
            e.field.on_timer(cx, &mut e.input, e.bounds, name);
        }
        if self.poll_local() | self.poll_preview() | self.poll_drop() {
            cx.request_redraw_all()
        }
    }
}

#[test]
fn dialog_menu_expires_on_blur_or_page_change() {
    let mut s = Sites {
        visible: true,
        ..Default::default()
    };
    s.single(Dialog::Form, "host", "Host", "example.org");
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    for blur in [false, true] {
        let e = &mut s.fields[0];
        e.bounds = Rect::new(0., 0., 180., 30.);
        let area = e.field.input_area(e.bounds, 1.);
        e.input.secondary_press(
            e.field.field_mut(),
            &mut gfx,
            area,
            (10., 10.),
            std::time::Instant::now(),
        );
        assert!(!s.cancel_inactive_editors(&Event::PointerLeave));
        assert!(s.fields[0].input.menu_open());
        if blur {
            assert!(s.cancel_inactive_editors(&Event::Focus(false)));
        } else {
            s.fields[0].bounds = Rect::default();
            assert!(s.cancel_inactive_editors(&Event::PointerLeave));
        }
        assert!(!s.fields[0].input.menu_open());
        assert_eq!(s.value("host"), "example.org");
    }
}

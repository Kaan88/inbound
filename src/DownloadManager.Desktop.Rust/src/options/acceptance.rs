//! UI interaction acceptance tests for Options parity gaps G22 and G23.
use super::Options;
use mdshared_text::Bitmap;
use mdshared_ui::gfx::{Gfx, Painter, Rect};
use serde_json::{Value, json};

impl Options {
    fn notice(&self) -> &str {
        &self.notice
    }
    fn page_name(&self) -> &'static str {
        self.pages()[self.page]
    }
    fn is_dirty(&self) -> bool {
        self.dirty()
    }
    fn is_closing_draft(&self) -> bool {
        self.closing_draft()
    }
    fn correlated_reply(&mut self, local: bool, kind: &str, body: &Value) {
        self.correlated(local, kind, body);
    }
    fn scroll_by(&mut self, dy: f32) {
        self.scroll = (self.scroll + dy).clamp(0., self.max_scroll);
    }
    fn editor_text(&self, key: &str) -> Option<&str> {
        self.editors.get(key).map(|e| e.field.text())
    }
    fn input_text(&mut self, key: &str, raw: &str) -> bool {
        if !self.visible || self.busy() {
            return false;
        }
        let Some(editor) = self.editors.get_mut(key) else {
            return false;
        };
        if editor.bounds.w <= 0. || editor.bounds.h <= 0. {
            return false;
        }
        editor.field.field_mut().set_text(raw);
        self.edit(key, raw);
        true
    }
}

fn full_hello() -> Value {
    json!({
        "hostKind": "windows",
        "capabilities": [
            "settings",
            "settingsCompareAndSwap",
            "updater",
            "remote",
            "torrents",
            "archives",
            "sites",
            "folderPicker"
        ]
    })
}

fn base_settings() -> Value {
    json!({
        "revision": 5,
        "defaultDownloadDirectory": "C:\\Users\\me\\Downloads",
        "launchAtStartup": false,
        "maxConcurrentDownloads": 4,
        "defaultConnections": 4,
        "maxConnectionsPerHost": 8,
        "proxy": {
            "mode": "manual",
            "address": "proxy.example.com:8080",
            "username": "alice",
            "hasPassword": true,
            "clearPassword": false
        },
        "siteLogins": [
            {
                "id": "50000000-0000-4000-8000-000000000001",
                "site": "https://data.example.org/private/",
                "username": "analyst",
                "hasPassword": true
            }
        ],
        "torrentsEnabled": true,
        "torrentRoute": "thisPc",
        "torrentChooseFiles": true,
        "torrentHandler": true,
        "torrentListenPort": 0,
        "torrentUpnp": true,
        "torrentSeedAfterDownload": true,
        "torrentUploadLimit": 0,
        "torrentDht": true,
        "torrentPex": true,
        "torrentLsd": true,
        "torrentEncryption": "prefer",
        "torrentUseProxy": false
    })
}

fn draw_hits(options: &mut Options) -> Vec<String> {
    let mut gfx = Gfx::new();
    let mut bitmap = Bitmap::new(900, 800);
    let mut painter = Painter::new(&mut bitmap, &mut gfx, 1.);
    let mut hits = Vec::new();
    options.draw(
        &mut painter,
        Rect::new(0., 0., 900., 800.),
        false,
        &mut |_, id| hits.push(id.to_owned()),
    );
    hits
}

fn has_hit(hits: &[String], id: &str) -> bool {
    hits.iter().any(|h| h == id)
}

#[test]
fn torrent_upload_limit_accepts_explicit_unlimited_but_rejects_a_sub_byte_limit() {
    let mut o = Options::default();
    let mut initial = base_settings();
    initial["torrentUploadLimit"] = json!(2048);
    o.open(&full_hello(), &initial, false);
    o.action("options.page:9");
    draw_hits(&mut o);
    o.scroll_by(235.);
    draw_hits(&mut o);

    assert!(o.input_text("torrentUploadLimit", "0.0001"));
    assert!(o.action("options.apply").is_none());
    assert_eq!(o.page_name(), "Torrents");
    assert!(!o.notice().is_empty());

    draw_hits(&mut o);
    assert!(o.input_text("torrentUploadLimit", "0"));
    assert_eq!(o.action("options.apply").unwrap().0, "settings.get");
    o.reply("settings.result", &json!({"ok": true, "settings": initial}));
    let (kind, body) = o.take_request().unwrap();
    assert_eq!(kind, "settings.update");
    assert_eq!(body["settings"]["torrentUploadLimit"], 0);
}

#[test]
fn g22_proxy_forget_password_blank_keeps_and_identity_change_requires_reentry() {
    let mut o = Options::default();
    let initial = base_settings();
    o.open(&full_hello(), &initial, false);
    assert!(o.action("options.page:4").is_none());
    assert_eq!(o.page_name(), "Proxy");

    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.toggle:proxy.clearPassword"));
    assert_eq!(o.editor_text("proxy.password"), Some(""));

    // Typing then blanking a write-only password must not leave Options dirty.
    assert!(o.input_text("proxy.password", "temporary-secret"));
    assert!(o.is_dirty());
    assert!(o.input_text("proxy.password", ""));
    assert!(!o.is_dirty());

    // Checking "Forget the saved password" disables the password field; unchecking restores clean state.
    o.action("options.toggle:proxy.clearPassword");
    assert!(o.is_dirty());
    let _ = draw_hits(&mut o);
    assert!(!o.input_text("proxy.password", "blocked-while-forgetting"));
    o.action("options.toggle:proxy.clearPassword");
    assert!(!o.is_dirty());

    // Blank password keeps saved password when saving an unrelated setting.
    o.action("options.page:0");
    o.action("options.toggle:launchAtStartup");
    assert_eq!(o.action("options.apply").unwrap().0, "settings.get");
    o.reply("settings.result", &json!({"ok": true, "settings": initial}));
    let (kind, payload) = o.take_request().unwrap();
    assert_eq!(kind, "settings.update");
    assert_eq!(payload["settings"]["launchAtStartup"], true);
    assert_eq!(payload["settings"]["proxy"]["clearPassword"], false);
    assert!(payload["settings"]["proxy"].get("password").is_none());
    let mut rev6 = initial.clone();
    rev6["revision"] = json!(6);
    rev6["launchAtStartup"] = json!(true);
    o.reply("settings.result", &json!({"ok": true, "settings": rev6}));
    assert!(!o.is_dirty());

    // Changing proxy username with a saved password requires re-entry or Forget.
    o.action("options.page:4");
    let _ = draw_hits(&mut o);
    assert!(o.input_text("proxy.username", "bob"));
    assert!(o.action("options.apply").is_none());
    assert_eq!(o.page_name(), "Proxy");
    assert!(!o.notice().is_empty());

    // Forgetting the saved password lets the identity change save cleanly without sending a password.
    o.action("options.toggle:proxy.clearPassword");
    assert_eq!(o.action("options.apply").unwrap().0, "settings.get");
    o.reply("settings.result", &json!({"ok": true, "settings": rev6}));
    let (kind, payload) = o.take_request().unwrap();
    assert_eq!(kind, "settings.update");
    assert_eq!(payload["settings"]["proxy"]["username"], "bob");
    assert_eq!(payload["settings"]["proxy"]["clearPassword"], true);
    assert!(payload["settings"]["proxy"].get("password").is_none());
    let mut rev7 = rev6.clone();
    rev7["revision"] = json!(7);
    rev7["proxy"]["username"] = json!("bob");
    rev7["proxy"]["hasPassword"] = json!(false);
    rev7["proxy"]["clearPassword"] = json!(false);
    o.reply("settings.result", &json!({"ok": true, "settings": rev7}));
    assert!(!o.is_dirty());

    // Saving a new password clears the write-only editor after Host acknowledgment.
    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.toggle:proxy.clearPassword"));
    assert!(o.input_text("proxy.password", "new-secret"));
    assert_eq!(o.action("options.apply").unwrap().0, "settings.get");
    o.reply("settings.result", &json!({"ok": true, "settings": rev7}));
    let (_, payload) = o.take_request().unwrap();
    assert_eq!(payload["settings"]["proxy"]["password"], "new-secret");
    assert!(!o.notice().contains("new-secret"));
    let mut rev8 = rev7.clone();
    rev8["revision"] = json!(8);
    rev8["proxy"]["address"] = json!("http://proxy.example.com:8080");
    rev8["proxy"]["hasPassword"] = json!(true);
    o.reply("settings.result", &json!({"ok": true, "settings": rev8}));
    assert_eq!(o.editor_text("proxy.password"), None);
    assert!(!o.is_dirty());

    // Re-selecting HTTP or re-typing the same host preserves explicit http:// without false identity drift.
    let _ = draw_hits(&mut o);
    o.action("options.choose:proxy.scheme:http");
    assert!(!o.is_dirty());
    let _ = draw_hits(&mut o);
    assert!(o.input_text("proxy.address", ""));
    assert!(o.input_text("proxy.address", "abcdefü.example:8080"));
    assert!(o.input_text("proxy.address", "proxy.example.com:8080"));
    assert!(!o.is_dirty());
}

#[test]
fn g22_site_logins_write_only_blank_keeps_and_identity_change_requires_password() {
    let mut o = Options::default();
    let initial = base_settings();
    o.open(&full_hello(), &initial, false);
    o.action("options.page:5");
    assert_eq!(o.page_name(), "Site logins");

    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.add:siteLogins"));
    assert!(has_hit(&hits, "options.remove:siteLogins:0"));
    assert_eq!(o.editor_text("siteLogins.0.password"), Some(""));

    // Blanking a typed password restores clean state (no dirty leak).
    assert!(o.input_text("siteLogins.0.password", "typed"));
    assert!(o.is_dirty());
    assert!(o.input_text("siteLogins.0.password", ""));
    assert!(!o.is_dirty());

    // Changing site identity without re-entering password is rejected on Apply.
    assert!(o.input_text("siteLogins.0.site", "https://other.example.org/private/"));
    assert!(o.action("options.apply").is_none());
    assert_eq!(o.page_name(), "Site logins");
    assert!(!o.notice().is_empty());

    // Re-entering password allows saving and clears the write-only field on reply.
    assert!(o.input_text("siteLogins.0.password", "replacement-secret"));
    assert_eq!(o.action("options.apply").unwrap().0, "settings.get");
    o.reply("settings.result", &json!({"ok": true, "settings": initial}));
    let (kind, payload) = o.take_request().unwrap();
    assert_eq!(kind, "settings.update");
    assert_eq!(
        payload["settings"]["siteLogins"][0]["password"],
        "replacement-secret"
    );
    let mut saved = initial.clone();
    saved["revision"] = json!(6);
    saved["siteLogins"][0]["site"] = json!("https://other.example.org/private/");
    o.reply("settings.result", &json!({"ok": true, "settings": saved}));
    assert_eq!(o.editor_text("siteLogins.0.password"), None);
    assert!(!o.is_dirty());
}

#[test]
fn g22_torbox_validate_clear_confirm_unsaved_block_and_immediate_vs_cancel() {
    let mut o = Options::default();
    o.open(&full_hello(), &base_settings(), false);
    assert_eq!(o.action("options.page:8").unwrap().0, "remote.account.get");
    assert_eq!(o.page_name(), "TorBox account");
    o.reply(
        "remote.account.result",
        &json!({
            "ok": true,
            "accounts": [{
                "provider": "torbox",
                "hasKey": true,
                "plan": "Pro",
                "premiumUntil": "2027-01-15T00:00:00Z"
            }]
        }),
    );

    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.saveKey"));
    assert!(has_hit(&hits, "options.validate"));
    assert!(has_hit(&hits, "options.clearKey"));
    assert!(!has_hit(&hits, "options.discardKey"));

    // Validate runs immediately.
    assert_eq!(
        o.action("options.validate").unwrap().0,
        "remote.account.validate"
    );
    o.reply(
        "remote.account.result",
        &json!({"ok": true, "accounts": [{"provider": "torbox", "hasKey": true}]}),
    );
    assert!(o.notice().contains("accepted"));

    // Typing an unsaved key enables Save/Discard and blocks Apply/OK/Cancel from any page.
    assert!(o.input_text("$secret.api", "tb_live_secret"));
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.saveKey"));
    assert!(has_hit(&hits, "options.discardKey"));
    o.action("options.page:0");
    o.action("options.toggle:launchAtStartup");
    for blocked in ["options.apply", "options.ok", "options.cancel"] {
        o.action("options.page:0");
        assert!(o.action(blocked).is_none());
        assert!(o.visible());
        assert_eq!(o.page_name(), "TorBox account");
        assert!(o.notice().contains("isn't saved"));
    }

    // Saving the key is immediate and triggers follow-up validation, clearing the input.
    assert_eq!(
        o.action("options.saveKey").unwrap().0,
        "remote.account.setKey"
    );
    o.correlated_reply(
        true,
        "remote.account.result",
        &json!({"ok": true, "accounts": [{"provider": "torbox", "hasKey": true}]}),
    );
    assert_eq!(o.editor_text("$secret.api"), None);
    assert_eq!(o.take_request().unwrap().0, "remote.account.validate");
    o.reply(
        "remote.account.result",
        &json!({"ok": true, "accounts": [{"provider": "torbox", "hasKey": true}]}),
    );
    assert!(o.notice().contains("Key saved"));

    // Clear key requires explicit confirmation; Cancel dismisses only the confirmation.
    assert!(o.action("options.clearKey").is_none());
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.confirm"));
    assert!(has_hit(&hits, "options.dismiss"));
    o.action("options.cancel");
    assert!(o.visible());
    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.confirm"));

    // Confirming clearKey acts immediately while the unrelated launchAtStartup edit remains cancellable.
    o.action("options.clearKey");
    assert_eq!(
        o.action("options.confirm").unwrap().0,
        "remote.account.clearKey"
    );
    o.reply(
        "remote.account.result",
        &json!({"ok": true, "accounts": []}),
    );
    assert_eq!(o.notice(), "Key cleared.");
    assert!(!o.notice().contains("tb_live_secret"));

    // Unreadable saved key disables Validate while keeping Clear key available.
    o.action("options.page:8");
    o.reply(
        "remote.account.result",
        &json!({"ok": true, "accounts": [{"provider": "torbox", "hasKey": false, "keyUnreadable": true}]}),
    );
    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.validate"));
    assert!(has_hit(&hits, "options.clearKey"));

    assert!(o.is_closing_draft());
    o.action("options.cancel");
    assert!(!o.visible());
}

#[test]
fn g23_missing_capabilities_disable_controls_without_unsupported_requests() {
    let mut o = Options::default();
    let minimal_hello = json!({
        "hostKind": "windows",
        "capabilities": ["settings", "settingsCompareAndSwap"]
    });
    o.open(&minimal_hello, &base_settings(), false);

    // TorBox account without "remote"
    assert!(o.action("options.page:8").is_none());
    assert!(o.notice().contains("provider accounts"));
    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.saveKey"));
    assert!(!has_hit(&hits, "options.validate"));
    assert!(!has_hit(&hits, "options.clearKey"));
    assert!(o.action("options.validate").is_none());
    assert!(o.action("options.clearKey").is_none());

    // Torrents without "torrents"
    assert!(o.action("options.page:9").is_none());
    assert!(o.notice().contains("Torrents are unavailable"));
    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.toggle:torrentsEnabled"));
    assert!(!has_hit(&hits, "options.toggle:torrentHandler"));
    assert!(!has_hit(&hits, "options.firewall:allow"));
    assert!(!has_hit(&hits, "options.firewall:remove"));

    // Extraction without "archives"
    assert!(o.action("options.page:10").is_none());
    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.toggle:$archive.autoExtract"));
    assert!(!has_hit(
        &hits,
        "options.choose:$archive.destination:folder"
    ));
    assert!(!has_hit(&hits, "options.browse:$archive.folder"));

    // Remote files without "sites"
    assert!(o.action("options.page:12").is_none());
    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.sitesToggle"));
    assert!(!has_hit(&hits, "options.sitesDownload"));
    assert!(!has_hit(&hits, "options.sitesCheck"));
}

#[test]
fn g23_torrents_handler_firewall_refusal_and_proxy_privacy_constraints() {
    let mut o = Options::default();
    let mut initial = base_settings();
    initial["proxy"] = json!({"mode": "system", "hasPassword": false});
    o.open(&full_hello(), &initial, false);

    o.action("options.page:9");
    assert_eq!(o.page_name(), "Torrents");
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.toggle:torrentHandler"));
    assert!(has_hit(&hits, "options.firewall:allow"));
    assert!(has_hit(&hits, "options.firewall:remove"));

    // Firewall review prompt appears and can be declined or dismissed with Cancel.
    o.action("options.firewall:allow");
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.firewall:confirm"));
    assert!(has_hit(&hits, "options.firewall:decline"));
    o.action("options.firewall:decline");
    assert!(o.notice().contains("wasn't changed"));
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.firewall:allow"));

    o.action("options.firewall:remove");
    assert!(!o.is_closing_draft());
    o.action("options.cancel");
    assert!(o.visible());
    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.firewall:confirm"));

    // Toggle handler and scroll to privacy/proxy controls.
    o.action("options.toggle:torrentHandler");
    o.scroll_by(500.);
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.toggle:torrentDht"));
    assert!(has_hit(&hits, "options.toggle:torrentPex"));
    assert!(has_hit(&hits, "options.toggle:torrentLsd"));
    assert!(has_hit(&hits, "options.combo:torrentEncryption"));
    assert!(has_hit(&hits, "options.toggle:torrentUseProxy"));

    o.action("options.toggle:torrentDht");
    o.action("options.combo:torrentEncryption");
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.choose:torrentEncryption:require"));
    o.action("options.choose:torrentEncryption:require");
    o.action("options.toggle:torrentUseProxy");

    // Enabling torrent proxy with Windows system proxy is blocked on Torrents.
    assert!(o.action("options.apply").is_none());
    assert_eq!(o.page_name(), "Torrents");
    assert!(o.notice().contains("system proxy"));

    // Switching Proxy to manual SOCKS5 unblocks saving all torrent/privacy edits.
    o.action("options.page:4");
    o.action("options.choose:proxy.mode:manual");
    o.action("options.choose:proxy.scheme:socks5");
    let _ = draw_hits(&mut o);
    assert!(o.input_text("proxy.address", "proxy.local:1080"));
    assert_eq!(o.action("options.apply").unwrap().0, "settings.get");
    o.reply("settings.result", &json!({"ok": true, "settings": initial}));
    let (kind, payload) = o.take_request().unwrap();
    assert_eq!(kind, "settings.update");
    assert_eq!(payload["settings"]["torrentHandler"], false);
    assert_eq!(payload["settings"]["torrentDht"], false);
    assert_eq!(payload["settings"]["torrentEncryption"], "require");
    assert_eq!(payload["settings"]["torrentUseProxy"], true);
    assert_eq!(
        payload["settings"]["proxy"]["address"],
        "socks5://proxy.local:1080"
    );
}

#[test]
fn g23_extraction_missing_extractor_and_custom_folder_flow() {
    let mut o = Options::default();
    o.open(&full_hello(), &base_settings(), false);
    assert_eq!(
        o.action("options.page:10").unwrap().0,
        "archive.settings.get"
    );
    assert_eq!(o.page_name(), "Extraction");
    o.reply(
        "archive.settings.result",
        &json!({
            "ok": true,
            "tool": {"available": false, "name": "7-Zip", "message": "7-Zip was not found."},
            "settings": {
                "autoExtract": false,
                "destination": "nextToArchive",
                "folder": "",
                "preserveFolders": true,
                "conflictPolicy": "rename",
                "deleteArchives": false
            }
        }),
    );

    // Extraction folder field and Browse button stay disabled until "This folder:" is chosen.
    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.browse:$archive.folder"));
    assert!(!o.input_text("$archive.folder", "D:\\Extracted"));

    // Choosing custom folder enables both input and folder picker, and requires a non-empty path.
    o.action("options.choose:$archive.destination:folder");
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.browse:$archive.folder"));
    assert!(o.action("options.apply").is_none());
    assert_eq!(o.page_name(), "Extraction");
    assert_eq!(o.notice(), "Choose an extraction folder.");

    // Picking a folder through Host populates the path and saves only changed extraction fields.
    assert_eq!(
        o.action("options.browse:$archive.folder").unwrap().0,
        "host.pickFolder"
    );
    o.reply("host.folderPicked", &json!({"path": "D:\\Extracted"}));
    assert_eq!(
        o.action("options.apply").unwrap(),
        (
            "archive.settings.set".into(),
            json!({"destination": "folder", "folder": "D:\\Extracted"})
        )
    );
    o.reply(
        "archive.settings.result",
        &json!({
            "ok": true,
            "tool": {"available": false, "name": "7-Zip", "message": "7-Zip was not found."},
            "settings": {
                "autoExtract": false,
                "destination": "folder",
                "folder": "D:\\Extracted",
                "preserveFolders": true,
                "conflictPolicy": "rename",
                "deleteArchives": false
            }
        }),
    );
    assert!(!o.is_dirty());
}

#[test]
fn g23_web_ui_password_first_bind_failure_and_ticket_validation() {
    let mut o = Options::default();
    o.open(&full_hello(), &base_settings(), false);
    assert_eq!(o.action("options.page:11").unwrap().0, "webui.get");
    assert_eq!(o.page_name(), "Web UI");
    let stopped_no_pw = json!({
        "enabled": false,
        "state": "stopped",
        "port": 8080,
        "hasPassword": false,
        "alsoReachableAs": []
    });
    o.reply("webui.status", &stopped_no_pw);

    // Password-first: Web UI toggle and Open in browser are disabled before a password exists.
    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.webToggle"));
    assert!(!has_hit(&hits, "options.password"));
    assert!(!has_hit(&hits, "options.webOpen"));
    assert!(o.action("options.webToggle").is_none());
    assert!(o.notice().contains("Set a password"));

    // Mismatched or too-short passwords are rejected locally.
    assert!(o.input_text("$secret.password", "short"));
    assert!(o.input_text("$secret.again", "short"));
    assert!(o.action("options.password").is_none());
    assert!(o.notice().contains("8 to 1024"));

    // Valid matching password acts immediately and unlocks the enable toggle.
    assert!(o.input_text("$secret.password", "valid-password-123"));
    assert!(o.input_text("$secret.again", "valid-password-123"));
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.password"));
    assert_eq!(o.action("options.password").unwrap().0, "webui.setPassword");
    let mut stopped_with_pw = stopped_no_pw.clone();
    stopped_with_pw["hasPassword"] = json!(true);
    o.reply("webui.status", &stopped_with_pw);
    assert_eq!(o.editor_text("$secret.password"), None);

    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.webToggle"));
    o.action("options.webToggle");
    o.scroll_by(200.);
    let _ = draw_hits(&mut o);
    assert!(o.input_text("$web.port", "9090"));

    // Bind failure on OK keeps Options open and reports the listener failure.
    assert_eq!(o.action("options.ok").unwrap().0, "webui.get");
    o.reply("webui.status", &stopped_with_pw);
    assert_eq!(
        o.take_request().unwrap(),
        ("webui.set".into(), json!({"enabled": true, "port": 9090}))
    );
    let bind_failed = json!({
        "enabled": true,
        "state": "failed",
        "port": 9090,
        "hasPassword": true,
        "alsoReachableAs": [],
        "error": "Port 9090 is already in use."
    });
    o.reply("webui.status", &bind_failed);
    assert!(o.visible());
    assert_eq!(o.page_name(), "Web UI");
    assert!(o.notice().contains("Port 9090 is already in use."));
    assert!(o.action("options.webOpen").is_none());

    // Switching to an available port transitions to running and enables Open in browser.
    let _ = draw_hits(&mut o);
    assert!(o.input_text("$web.port", "9091"));
    assert_eq!(o.action("options.apply").unwrap().0, "webui.get");
    o.reply("webui.status", &bind_failed);
    assert_eq!(
        o.take_request().unwrap(),
        ("webui.set".into(), json!({"port": 9091}))
    );
    let running = json!({
        "enabled": true,
        "state": "running",
        "port": 9091,
        "hasPassword": true,
        "alsoReachableAs": [],
        "firewall": "missing",
        "ruleName": "Inbound Download Manager web UI",
        "bridgePath": "C:\\Inbound\\DownloadManager.Server.exe"
    });
    o.reply("webui.status", &running);
    assert!(!o.is_dirty());

    o.scroll_by(400.);
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.webOpen"));
    assert!(has_hit(&hits, "options.firewall:private"));
    assert!(has_hit(&hits, "options.firewall:public"));

    // Web UI firewall prompt shows confirmation and respects decline.
    o.action("options.firewall:private");
    let _ = draw_hits(&mut o);
    o.scroll_by(400.);
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.firewall:confirm"));
    assert!(has_hit(&hits, "options.firewall:decline"));
    o.action("options.firewall:decline");
    assert!(o.notice().contains("wasn't changed"));

    // Open in browser rejects non-loopback, wrong-port, wrong-path, or empty ticket URLs safely.
    for bad_url in [
        "https://evil.example/api/auth/ticket?t=abc",
        "http://127.0.0.1:8080/api/auth/ticket?t=abc",
        "http://127.0.0.1:9091/other?t=abc",
        "http://127.0.0.1:9091/api/auth/ticket?t=",
    ] {
        assert_eq!(o.action("options.webOpen").unwrap().0, "webui.openTicket");
        o.reply("webui.ticket", &json!({"url": bad_url}));
        assert_eq!(o.notice(), "Could not open the local Web UI.");
    }
}

#[test]
fn g23_remote_files_missing_rclone_retry_update_custom_path_and_immediate_cancel() {
    let mut o = Options::default();
    o.open(&full_hello(), &base_settings(), false);
    assert_eq!(o.action("options.page:12").unwrap().0, "sites.get");
    assert_eq!(o.page_name(), "Remote files");
    let missing = json!({
        "enabled": true,
        "rclone": "missing",
        "rcloneSource": null,
        "rcloneVersion": null,
        "autoUpdateRclone": true,
        "ownRclonePath": "",
        "maxTransfers": 3
    });
    o.reply("sites.status", &missing);

    // Missing rclone shows Download + Not now prompt; deferring hides Not now while keeping Download.
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.sitesDownload"));
    assert!(has_hit(&hits, "options.sitesLater"));
    assert!(!has_hit(&hits, "options.sitesCheck"));
    assert!(!has_hit(&hits, "options.sitesInstall"));
    o.action("options.sitesLater");
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.sitesDownload"));
    assert!(!has_hit(&hits, "options.sitesLater"));

    // Failed download preserves Retry prompt and surfaces the error.
    assert_eq!(
        o.action("options.sitesDownload").unwrap(),
        ("sites.rclone.install".into(), json!({"version": null}))
    );
    o.reply("error", &json!({"error": "Download failed."}));
    assert_eq!(o.notice(), "Download failed.");
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.sitesDownload"));
    assert!(has_hit(&hits, "options.sitesLater"));

    // Successful retry with available update unlocks Check and Update to v1.77.0.
    assert_eq!(
        o.action("options.sitesDownload").unwrap().0,
        "sites.rclone.install"
    );
    let with_update = json!({
        "enabled": true,
        "rclone": "running",
        "rcloneSource": "downloaded",
        "rcloneVersion": "1.76.0",
        "autoUpdateRclone": true,
        "ownRclonePath": "",
        "maxTransfers": 3,
        "rcloneUpdate": {"state": "ready", "version": "1.77.0"}
    });
    o.reply("sites.status", &with_update);
    let hits = draw_hits(&mut o);
    assert!(!has_hit(&hits, "options.sitesDownload"));
    assert!(has_hit(&hits, "options.sitesCheck"));
    assert!(has_hit(&hits, "options.sitesInstall"));

    assert_eq!(
        o.action("options.sitesInstall").unwrap(),
        ("sites.rclone.install".into(), json!({"version": "1.77.0"}))
    );
    let updated = json!({
        "enabled": true,
        "rclone": "running",
        "rcloneSource": "downloaded",
        "rcloneVersion": "1.77.0",
        "autoUpdateRclone": true,
        "ownRclonePath": "",
        "maxTransfers": 3,
        "rcloneUpdate": null
    });
    o.reply("sites.status", &updated);

    // Custom rclone path commits immediately via preflight + sites.setEnabled.
    o.scroll_by(400.);
    let hits = draw_hits(&mut o);
    assert!(has_hit(&hits, "options.sitesPath"));
    assert!(o.input_text("$sites.ownRclonePath", "C:\\Tools\\rclone.exe"));
    assert_eq!(o.action("options.sitesPath").unwrap().0, "sites.get");
    o.reply("sites.status", &updated);
    assert_eq!(
        o.take_request().unwrap(),
        (
            "sites.setEnabled".into(),
            json!({
                "enabled": true,
                "expectedEnabled": true,
                "ownRclonePath": "C:\\Tools\\rclone.exe"
            })
        )
    );
    let mut with_custom = updated.clone();
    with_custom["rcloneSource"] = json!("own");
    with_custom["ownRclonePath"] = json!("C:\\Tools\\rclone.exe");
    o.reply("sites.status", &with_custom);
    assert!(!o.is_dirty());

    // Entering an invalid maxTransfers then turning Remote files off clears the hidden invalid state.
    let _ = draw_hits(&mut o);
    assert!(o.input_text("$sites.maxTransfers", "99"));
    assert!(o.is_dirty());
    assert_eq!(o.action("options.sitesToggle").unwrap().0, "sites.get");
    o.reply("sites.status", &with_custom);
    assert_eq!(
        o.take_request().unwrap(),
        (
            "sites.setEnabled".into(),
            json!({"enabled": false, "expectedEnabled": true})
        )
    );
    let mut disabled = with_custom.clone();
    disabled["enabled"] = json!(false);
    o.reply("sites.status", &disabled);
    assert!(!o.is_dirty());

    // Immediate Remote files changes do not make OK/Apply dirty, and survive Cancel of other edits.
    o.action("options.page:0");
    o.action("options.toggle:launchAtStartup");
    assert!(o.is_closing_draft());
    o.action("options.cancel");
    assert!(!o.visible());
}

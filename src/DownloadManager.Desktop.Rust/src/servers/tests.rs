use super::*;

const ID: &str = "abcdef0123456789abcdef0123456789";
fn entry() -> Value {
    json!({"id":ID,"name":"Saved","address":"https://saved.invalid/","sealedToken":"opaque","hostKind":"server","lastVersion":"1"})
}

#[test]
fn origin_and_consent_follow_the_address() {
    assert_eq!(address("Home/path?q=1").unwrap().base, "http://home:8080/");
    assert_eq!(address("home:80").unwrap().base, "http://home/");
    assert!(!address("[::1]:8080").unwrap().insecure);
    assert!(!address("127.0.0.1").unwrap().insecure);
    assert!(address("localhost.invalid").unwrap().insecure);
    for bad in [
        "https://user:pass@host",
        "ftp://host",
        "http:///path",
        "host:65536",
        "host:80:80",
        "[::1]@host",
    ] {
        assert!(address(bad).is_none());
    }
    let mut s = Servers::default();
    s.open("server-add");
    s.fields[1].field_mut().set_text("other.invalid");
    s.fields[2].field_mut().set_text("one-use");
    assert!(s.action("server.save").is_none());
    s.action("server.http");
    let (_, test) = s.action("server.test").unwrap();
    assert!(test.get("password").is_none());
    s.reply("server.test", &json!({"ok":true}));
    let (_, save) = s.action("server.save").unwrap();
    assert_eq!(save["password"], "one-use");
    assert!(s.fields[2].is_empty());
    s.reply("server.save", &json!({"ok":false,"error":"one-use"}));
    assert!(!s.message.contains("one-use"));
}

#[test]
fn edit_without_repair_and_cancel_guard() {
    let mut s = Servers::default();
    s.load(&[entry()], None);
    s.open("servers-list");
    s.action(&format!("server.select:{ID}"));
    s.action("server.edit");
    assert!(!s.dirty());
    s.fields[0].field_mut().set_text("Renamed");
    s.open("servers-switch");
    assert!(s.action("server.switch:").is_none());
    s.action(CANCEL);
    assert!(s.discard);
    s.action(CANCEL);
    assert_eq!(s.fields[0].text(), "Renamed");
    let (_, save) = s.action("server.save").unwrap();
    assert_eq!(save["id"], ID);
    assert!(save.get("password").is_none() && save.get("sealedToken").is_none());
    s.reply("server.save", &json!({"ok":true,"id":ID}));
    s.action("server.edit");
    s.fields[1].field_mut().set_text("https://other.invalid/");
    assert!(s.action("server.save").is_none());
}

#[test]
fn removal_is_explicit_and_switch_never_contains_credentials() {
    let mut s = Servers::default();
    s.load(&[entry()], None);
    s.open("servers-list");
    s.action(&format!("server.select:{ID}"));
    assert!(s.action("server.remove").is_none());
    assert_eq!(s.focus, CANCEL);
    s.action(CANCEL);
    assert!(s.action("server.confirm").is_none());
    assert_eq!(s.action("server.show").unwrap().1, json!({"id":ID}));
    s.reply("server.switch", &json!({"ok":false}));
    assert!(s.visible());
    s.action("server.remove");
    assert_eq!(s.action("server.confirm").unwrap().1, json!({"id":ID}));
}

#[test]
fn repair_requires_fresh_password_after_failure_and_preserves_dirty_guard() {
    let mut s = Servers::default();
    s.load(&[entry()], None);
    s.open("servers-list");
    assert!(s.open_repair(ID, true));
    assert_eq!(s.focus, "server.password");
    assert!(s.action("server.save").is_none());
    s.fields[2].field_mut().set_text("one-use");
    s.action(CANCEL);
    assert!(s.discard && !s.open_repair(ID, false));
    s.action(CANCEL);
    let (_, save) = s.action("server.save").unwrap();
    assert_eq!(save["id"], ID);
    assert_eq!(save["password"], "one-use");
    s.action(CANCEL);
    assert!(s.visible() && s.pending == Some("server.save"));
    s.reply("server.save", &json!({"ok":false}));
    assert!(s.action("server.save").is_none());
}

#[test]
fn chooser_uses_advertised_folders_and_only_returns_server_resolved_paths() {
    let mut s = Servers::default();
    s.load(&[entry()], Some(ID));
    s.open("server-folder");
    assert!(s.action("server.roots").is_none());
    s.reply("server.hello", &json!({"capabilities":["folders"]}));
    s.open("server-folder");
    let open = s.take_action().unwrap();
    assert_eq!(s.action(&open).unwrap().1, json!({"path":null}));
    s.reply(
        "folders.browseResult",
        &json!({"ok":true,"folders":[{"name":"root","path":"/root"}]}),
    );
    assert_eq!(
        s.action("server.folder:0").unwrap().1,
        json!({"path":"/root"})
    );
    s.reply("folders.browseResult", &json!({"ok":true,"path":"/root"}));
    s.action("server.new");
    s.fields[1].field_mut().set_text("../bad");
    assert!(s.action("server.create").is_none());
    s.fields[1].field_mut().set_text("new");
    assert_eq!(
        s.action("server.create").unwrap().1,
        json!({"parent":"/root","name":"new"})
    );
    s.action(CANCEL);
    assert!(s.visible() && s.pending == Some("folders.create"));
    s.reply(
        "folders.browseResult",
        &json!({"ok":true,"path":"/root/new"}),
    );
    s.fields[0].field_mut().set_text("/outside");
    assert!(s.action("server.choose").is_some());
    s.reply(
        "folders.browseResult",
        &json!({"ok":false,"error":"Forbidden"}),
    );
    assert!(s.take_folder().is_none());
    s.fields[0].field_mut().set_text("/root/new");
    s.action("server.choose");
    assert_eq!(s.take_folder().as_deref(), Some("/root/new"));
    s.open("server-folder");
    s.action("server.roots");
    s.load(&[entry()], None);
    s.reply("folders.browseResult", &json!({"ok":true,"path":"/stale"}));
    assert!(!s.visible() && s.take_folder().is_none());
}

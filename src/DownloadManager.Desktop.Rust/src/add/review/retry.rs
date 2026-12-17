use super::*;

const MAGNET: &str = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
const WEB: &str = "https://files.test/download.zip?part=1";

fn chosen(input: &str, result: &Value, choice: &str) -> Add {
    let mut a = Add::default();
    a.set_route_capabilities(&json!({"capabilities":["torrents","remoteOrdinaryWeb"]}));
    a.update_settings(&json!({"revision":1,"torrentsEnabled":true}));
    a.set_provider_configured(true);
    a.set_links(input);
    a.action("add.review.open");
    a.action("add.review.check").unwrap();
    a.reply("remote.classify", result);
    a.action("add.review.done");
    a.action("add.route.0");
    a.action(choice);
    a.action("add.review.open");
    a
}

fn retry(a: &mut Add, result: &Value) {
    assert_eq!(a.action("add.review.retry").unwrap().0, "remote.classify");
    a.reply("remote.classify", result);
}

#[test]
fn invalid_file_refresh_cannot_upgrade_cached_only_to_uncached_consent() {
    let mut a = chosen(
        MAGNET,
        &json!({"ok":true,"kind":"magnet","cached":true}),
        "add.choice.2",
    );
    assert!(a.rows[0].only_if_cached);
    retry(&mut a, &json!({"ok":true,"kind":"magnet","files":[]}));
    assert!(!a.rows[0].eligible());
    retry(&mut a, &json!({"ok":true,"kind":"magnet","cached":false}));
    let (kind, body) = a.action("add.start").unwrap();
    assert_eq!(kind, "remote.add");
    assert_eq!(body["approveUncached"], false);
}

#[test]
fn provider_menu_choice_survives_cache_hit_but_not_replacement_input() {
    let mut a = chosen(
        MAGNET,
        &json!({"ok":true,"kind":"magnet","cached":false}),
        "add.choice.1",
    );
    let cached = json!({"ok":true,"kind":"magnet","cached":true});
    retry(&mut a, &json!({"ok":false}));
    retry(&mut a, &cached);
    assert!(a.rows[0].via == Route::Torrent);
    a.set_links(&format!("{MAGNET}&dn=Other"));
    a.action("add.review.open");
    a.action("add.review.check").unwrap();
    a.reply("remote.classify", &cached);
    assert!(a.rows[0].via == Route::LocalMagnet);
}

#[test]
fn replacing_a_provider_cannot_reroute_a_local_magnet() {
    let result = json!({"ok":true,"kind":"magnet","cached":true,"files":[
        {"fileId":"1","relativePath":"a.zip","size":42,"selectable":true}]});
    let mut a = chosen(MAGNET, &result, "add.choice.0");
    a.provider_account_event(true);
    assert!(a.rows[0].files.is_none());
    assert!(a.rows[0].torrent_badge.is_none());
    assert!(a.action("add.review.check").is_none());
    retry(&mut a, &result);
    assert_eq!(a.action("add.start").unwrap().0, "torrent.add");
}

#[test]
fn local_magnet_keeps_local_submission_and_refreshes_cache_hint() {
    let mut result = json!({"ok":true,"kind":"magnet","providerName":"TorBox","cached":true,
        "files":[{"fileId":"7","relativePath":"a.zip","size":42,"selectable":true}]});
    let mut a = chosen(MAGNET, &result, "add.choice.0");
    assert_eq!(a.rows[0].cached, Some(true));
    retry(&mut a, &json!({"ok":false}));
    assert!(a.rows[0].via == Route::LocalMagnet);
    assert!(a.rows[0].torrent_badge.is_none());
    result["cached"] = json!(false);
    retry(&mut a, &result);
    assert_eq!(a.rows[0].cached, Some(false));
    assert!(a.rows[0].label.contains("This PC"));
    result["files"] = Value::Null;
    result["cached"] = json!(true);
    retry(&mut a, &result);
    let badge = a.rows[0].torrent_badge.as_ref().unwrap();
    assert_eq!(a.rows[0].cached, Some(true));
    assert_eq!(badge.size, None);
    assert!(a.rows[0].files.is_some());
    let (kind, body) = a.action("add.start").unwrap();
    assert_eq!(kind, "torrent.add");
    assert_eq!(body["files"], "askWhenReady");
    assert!(body.get("fileIds").is_none());
}

#[test]
fn ordinary_retry_keeps_choice_and_allows_switching_after_failure() {
    let ordinary = json!({"ok":true,"kind":"ordinaryLink","webProvider":"torbox","webAccountRevision":"reviewed"});
    for choice in ["add.choice.0", "add.choice.1"] {
        let mut a = chosen(WEB, &ordinary, choice);
        retry(&mut a, &ordinary);
        retry(&mut a, &json!({"ok":true,"kind":"undetermined"}));
        a.action("add.review.retry").unwrap();
        a.failed("remote.classify", "offline", false);
        assert!(a.rows[0].ordinary_link);
        a.action("add.review.done");
        assert!(a.can_route(0));
        if choice == "add.choice.0" {
            assert!(a.rows[0].via == Route::Direct);
            a.action("add.route.0");
            a.action("add.choice.1");
        }
        let (kind, body) = a.action("add.start").unwrap();
        assert_eq!(kind, "remote.add");
        assert_eq!(body["webProvider"], "torbox");
    }
}

#[test]
fn changed_web_class_requires_reselection_even_after_another_retry() {
    let ordinary = json!({"ok":true,"kind":"ordinaryLink"});
    let mut a = chosen(WEB, &ordinary, "add.choice.1");
    let direct = json!({"ok":true,"kind":"providerDirectLink"});
    retry(&mut a, &direct);
    assert!(!a.rows[0].ordinary_link);
    assert!(!a.rows[0].selected);
    retry(&mut a, &direct);
    assert!(a.action("add.start").is_none());
    a.action("add.row.0");
    assert_eq!(a.action("add.start").unwrap().0, "job.add");
}

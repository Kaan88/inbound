use super::*;

fn edit(add: &mut Add, index: usize, text: &str) {
    add.fields[index].field.field_mut().set_text(text);
}

fn open(links: &str) -> Add {
    let mut add = Add::default();
    add.set_links(links);
    add.action("add.review.open");
    add
}

const MAGNET: &str = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Sample";
const WEB: &str = "https://files.test/download.zip?part=1";
const ROUTES: &[&str] = &["torrents", "remoteOrdinaryWeb"];

fn smart_add(input: &str, capabilities: &[&str], result: Value) -> Add {
    let mut a = Add::default();
    a.set_route_capabilities(&json!({"capabilities":capabilities}));
    a.update_settings(&json!({"revision":1,"torrentsEnabled":true}));
    a.set_provider_configured(true);
    a.set_links(input);
    a.action("add.review.open");
    let (kind, request) = a.action("add.review.check").unwrap();
    assert_eq!(kind, "remote.classify");
    assert_eq!(request["text"], input);
    let mut result = result;
    if result["kind"] == "ordinaryLink" && result.get("webProvider").is_none() {
        result["webProvider"] = json!("torbox");
        result["webAccountRevision"] = json!("reviewed");
    }
    a.reply("remote.classify", &result);
    a
}

fn choose_route(a: &mut Add, choice: &str) {
    assert!(a.action("add.route.0").is_none());
    assert!(a.action(choice).is_none());
}

#[test]
fn cached_single_magnet_respects_route_preference_and_local_availability() {
    for (route, caps, enabled, expected) in [
        ("ask", ROUTES, true, "torrent.add"),
        ("thisPc", ROUTES, true, "torrent.add"),
        ("provider", ROUTES, true, "remote.add"),
        ("thisPc", &[][..], true, "remote.add"),
        ("thisPc", ROUTES, false, "remote.add"),
    ] {
        let mut a = open(MAGNET);
        a.set_route_capabilities(&json!({"capabilities":caps}));
        a.set_provider_configured(true);
        a.update_settings(&json!({"torrentRoute":route}));
        a.update_settings(&json!({"revision":2,"torrentsEnabled":enabled}));
        a.update_settings(&json!({"revision":1,"torrentRoute":"provider"}));
        assert!(a.action("add.start").is_none());
        let (kind, request) = a.action("add.review.check").unwrap();
        assert_eq!(kind, "remote.classify");
        assert_eq!(request["withFiles"], true);
        a.reply(
            "remote.classify",
            &json!({"ok":true,"kind":"magnet","cached":true}),
        );
        let (kind, body) = a.action("add.start").unwrap();
        assert_eq!(kind, expected);
        if kind == "torrent.add" {
            assert_eq!(body["files"], "askWhenReady");
            assert!(body.get("fileIds").is_none());
        }
    }
}

#[test]
fn cached_single_magnet_cannot_bypass_invalid_provider_files() {
    for files in [
        json!([]),
        json!([{"fileId":"1","relativePath":"a","size":5,"selectable":false}]),
    ] {
        let mut a = smart_add(
            MAGNET,
            ROUTES,
            json!({"ok":true,"kind":"magnet","cached":true,"files":files}),
        );
        assert!(a.rows[0].via == Route::Unsupported);
        assert!(a.action("add.start").is_none());
    }
}

#[test]
fn smart_add_local_magnet_asks_for_files_and_switching_back_restores_torbox_ids() {
    for back_to_torbox in [false, true] {
        let mut a = smart_add(
            MAGNET,
            ROUTES,
            json!({"ok":true,"kind":"magnet","files":[
                {"fileId":"17","relativePath":"root/a","size":8,"selectable":true},
                {"fileId":"23","relativePath":"root/b","size":9,"selectable":true}
            ]}),
        );
        a.action("add.review.files.open");
        a.action("add.review.files.tick:2");
        a.action("add.review.files.done");
        a.action("add.review.done");
        choose_route(&mut a, "add.choice.0");
        if back_to_torbox {
            choose_route(&mut a, "add.choice.1");
        }
        let (kind, body) = a.action("add.start").unwrap();
        assert_eq!(body["input"], MAGNET);
        if back_to_torbox {
            assert_eq!(kind, "remote.add");
            assert_eq!(body["selection"], "chosen");
            assert_eq!(body["fileIds"], json!(["17"]));
            assert!(body.get("webProvider").is_none());
        } else {
            assert_eq!(kind, "torrent.add");
            assert_eq!(body["files"], "askWhenReady");
            assert!(body.get("fileIds").is_none());
            assert!(body.get("fileIndexes").is_none());
            assert!(body.get("selection").is_none());
        }
    }
}

#[test]
fn ordinary_redownload_can_switch_to_provider_with_the_original_folder() {
    let source =
        json!({"id":"a","state":"completed","url":WEB,"destinationDirectory":"C:/original"});
    let mut a = Add::default();
    a.set_route_capabilities(&json!({"capabilities":ROUTES}));
    a.set_provider_configured(true);
    a.update_jobs(std::slice::from_ref(&source));
    a.set_links(WEB);
    assert!(!a.rows[0].selected);
    assert!(a.redownload_destination(&source));
    a.update_jobs(std::slice::from_ref(&source));
    a.action("add.review.open");
    assert_eq!(a.action("add.review.check").unwrap().0, "remote.classify");
    a.reply(
        "remote.classify",
        &json!({"ok":true,"kind":"ordinaryLink","webProvider":"torbox","webAccountRevision":"r"}),
    );
    a.action("add.review.done");
    assert!(a.rows[0].allow_duplicate && a.can_route(0));
    choose_route(&mut a, "add.choice.1");
    let (kind, body) = a.action("add.start").unwrap();
    assert_eq!(kind, "remote.add");
    assert_eq!(body["destination"], "C:/original");
    assert_eq!(body["expectedWebAccount"], "r");
}

#[test]
fn unrecognized_web_provider_never_offers_torbox() {
    for provider in [Value::Null, json!("other")] {
        let mut a = smart_add(
            WEB,
            ROUTES,
            json!({"ok":true,"kind":"ordinaryLink","webProvider":provider,"webAccountRevision":"r"}),
        );
        a.action("add.review.done");
        assert!(!a.can_route(0));
        assert_eq!(a.action("add.start").unwrap().0, "job.add");
    }
}

#[test]
fn smart_add_ordinary_web_requires_explicit_torbox_choice() {
    for choice in [None, Some("add.choice.1"), Some("add.choice.0")] {
        let mut a = smart_add(WEB, ROUTES, json!({"ok":true,"kind":"ordinaryLink"}));
        a.action("add.review.done");
        if let Some(choice) = choice {
            if choice == "add.choice.0" {
                choose_route(&mut a, "add.choice.1");
            }
            choose_route(&mut a, choice);
        }
        let (kind, body) = a.action("add.start").unwrap();
        if choice == Some("add.choice.1") {
            assert_eq!(kind, "remote.add");
            assert_eq!(body["input"], WEB);
            assert_eq!(body["webProvider"], "torbox");
            assert_eq!(body["expectedWebAccount"], "reviewed");
            assert_eq!(body["approveUncached"], true);
        } else {
            assert_eq!(kind, "job.add");
            assert_eq!(body["url"], WEB);
            assert!(body.get("webProvider").is_none());
        }
    }
}

#[test]
fn smart_add_refuses_overrides_for_ineligible_links_and_missing_capabilities() {
    for (input, class, capabilities, choice, expected) in [
        (WEB, "providerDirectLink", ROUTES, "add.choice.1", "job.add"),
        (WEB, "hosterLink", ROUTES, "add.choice.0", "remote.add"),
        (WEB, "ordinaryLink", &[][..], "add.choice.1", "job.add"),
        (MAGNET, "magnet", &[][..], "add.choice.0", "remote.add"),
    ] {
        let mut a = smart_add(input, capabilities, json!({"ok":true,"kind":class}));
        a.action("add.review.done");
        choose_route(&mut a, choice);
        let (kind, body) = a.action("add.start").unwrap();
        assert_eq!(kind, expected, "{class}");
        assert_ne!(body["webProvider"], "torbox");
    }
}

#[test]
fn smart_add_replacing_account_discards_web_approval_and_stale_menu_choice() {
    let ordinary = json!({"ok":true,"kind":"ordinaryLink"});
    let mut a = smart_add(WEB, ROUTES, ordinary.clone());
    a.action("add.review.done");
    choose_route(&mut a, "add.choice.1");
    a.action("add.route.0");
    a.provider_account_event(true);
    assert!(a.action("add.choice.1").is_none());
    assert!(a.action("add.start").is_none());
    a.action("add.review.open");
    assert_eq!(a.action("add.review.retry").unwrap().0, "remote.classify");
    a.reply("remote.classify", &ordinary);
    a.action("add.review.done");
    assert!(a.action("add.start").is_none());
    a.action("add.row.0");
    assert_eq!(a.action("add.start").unwrap().0, "job.add");
}

#[test]
fn smart_add_uncertain_writes_cannot_replay_even_after_an_empty_jobs_snapshot() {
    for (input, class, choice, expected) in [
        (MAGNET, "magnet", "add.choice.0", "torrent.add"),
        (WEB, "ordinaryLink", "add.choice.1", "remote.add"),
    ] {
        let mut a = smart_add(input, ROUTES, json!({"ok":true,"kind":class}));
        a.action("add.review.done");
        choose_route(&mut a, choice);
        assert_eq!(a.action("add.start").unwrap().0, expected);
        a.failed(expected, "lost reply", true);
        assert!(a.action("add.next").is_none());
        a.reply("jobs.snapshot", &json!({"jobs":[]}));
        choose_route(&mut a, choice);
        assert!(a.action("add.start").is_none());
        assert!(a.action("add.later").is_none());
    }
}

#[test]
fn managed_fragment_credentials_are_removed_before_review_or_handoff() {
    let mut a = Add::default();
    a.set_managed("Home");
    a.set_provider_configured(true);
    for tail in [
        "#access_token=secret",
        "#/signin?%61ccess%5ftoken=secret",
        "?view=1#/return?next=ok&%41PI_key=secret",
        "?view=1#route?refresh%5Ftoken=secret",
        "#!/%70assword=secret",
        "#token=secret&x=1",
    ] {
        a.set_links(&format!("https://files.test/file{tail}"));
        assert!(!a.input_text().contains("secret"));
        assert!(a.action("add.check").is_none());
        assert!(a.action("add.start").is_none());
        a.action("add.review.open");
        assert!(a.action("add.review.check").is_none());
    }
    for input in [
        "magnet:?xt=urn:btih:123#access_token=secret",
        "https://files.test/file#/route%3Faccess%5ftoken=secret",
    ] {
        a.set_links(input);
        assert!(!a.input_text().contains("secret"));
    }
    a.set_links("https://files.test/file?sig=a%20b#/view?tab=1");
    assert_eq!(
        a.action("add.check").unwrap().1["text"],
        "https://files.test/file?sig=a%20b#/view?tab=1"
    );
}

#[test]
fn retry_with_unknown_or_changed_files_cannot_expand_a_confirmed_choice() {
    for (input, kind) in [
        ("magnet:?xt=urn:btih:123", "magnet"),
        (r"C:\data\test.torrent", "torrentFile"),
    ] {
        for refreshed in [
            Value::Null,
            json!([
                {"fileId":"1","relativePath":"root/one","size":8,"selectable":true},
                {"fileId":"3","relativePath":"root/new","size":14,"selectable":true}
            ]),
        ] {
            let mut a = open(input);
            a.action("add.review.check").unwrap();
            a.reply(
                "remote.classify",
                &json!({"ok":true,"kind":kind,"files":[
                    {"fileId":"1","relativePath":"root/one","size":8,"selectable":true},
                    {"fileId":"2","relativePath":"root/two","size":9,"selectable":true}
                ]}),
            );
            a.action("add.review.files.open");
            a.action("add.review.files.tick:2");
            a.action("add.review.files.done");
            a.action("add.review.retry").unwrap();
            a.reply(
                "remote.classify",
                &json!({"ok":true,"kind":kind,"files":refreshed}),
            );
            let (_, body) = a.action("add.start").unwrap();
            assert_eq!(body["selection"], "chosen");
            if kind == "magnet" {
                assert_eq!(body["fileIds"], json!(["1"]));
            } else {
                assert_eq!(body["filePaths"], json!([{"path":"root/one","size":8}]));
            }
        }
    }
}

#[test]
fn account_changes_discard_direct_overrides_confirmed_routes_and_stale_checks() {
    let mut a = open("https://files.test/one\nhttps://files.test/two\nhttps://files.test/three");
    a.action("add.review.check").unwrap();
    a.reply("remote.classify", &json!({"ok":true,"kind":"undetermined"}));
    a.action("add.next").unwrap();
    a.reply("remote.classify", &json!({"ok":true,"kind":"ordinaryLink"}));
    a.action("add.next").unwrap();
    a.reply("remote.classify", &json!({"ok":true,"kind":"hosterLink"}));
    a.action("add.review.direct");
    assert!(a.rows[0].via == Route::Direct);
    a.set_provider_configured(true);
    assert!(a.action("add.next").is_none());
    assert!(a.rows.iter().all(|r| r.via == Route::Plain));
    assert_eq!(a.action("add.start").unwrap().0, "remote.classify");
    a.set_provider_configured(false);
    a.reply("remote.classify", &json!({"ok":true,"kind":"hosterLink"}));
    assert!(a.action("add.next").is_none());
    assert!(!a.rows[0].via.remote());
}

#[test]
fn replacing_a_configured_account_requires_fresh_classification() {
    let mut a = open("https://files.test/one");
    a.set_provider_configured(true);
    assert_eq!(a.action("add.review.check").unwrap().0, "remote.classify");
    a.reply("remote.classify", &json!({"ok":true,"kind":"hosterLink"}));
    assert!(a.rows[0].via.remote());
    a.provider_account_event(true);
    assert!(!a.rows[0].via.remote());
    assert_eq!(a.action("add.start").unwrap().0, "remote.classify");
}

#[test]
fn account_change_during_provider_write_preserves_reply_and_never_replays_jobs() {
    let mut a = open("https://files.test/[1-3]");
    a.set_provider_configured(true);
    for i in 0..3 {
        a.action(if i == 0 { "add.start" } else { "add.next" })
            .unwrap();
        a.reply("remote.classify", &json!({"ok":true,"kind":"hosterLink"}));
    }
    a.action("add.start").unwrap();
    a.reply("remote.add", &json!({"ok":true}));
    let (_, second) = a.action("add.next").unwrap();
    assert_eq!(second["input"], "https://files.test/2");
    a.set_provider_configured(false);
    assert!(a.rows[1].via == Route::Hoster);
    assert!(a.action("add.next").is_none());
    a.reply("remote.add", &json!({"ok":true}));
    assert!(a.action("add.next").is_none());
    assert!(a.rows[0].accepted && a.rows[1].accepted);
    assert!(!a.rows[2].via.remote());
    assert!(a.action("add.start").is_none());
    a.set_provider_configured(true);
    a.update_jobs(&[]);
    let (kind, body) = a.action("add.start").unwrap();
    assert_eq!(kind, "remote.classify");
    assert_eq!(body["text"], "https://files.test/3");
}

#[test]
fn queue_broadcast_stops_unsent_rows_only_on_identity_loss() {
    for generation in [None, Some("replacement"), Some("original")] {
        let mut a = open("https://files.test/[1-2]");
        a.update_settings(
            &json!({"revision":7,"queues":[{"name":"Old","id":7,"generation":"original"}]}),
        );
        for i in 0..2 {
            a.action(if i == 0 {
                "add.review.check"
            } else {
                "add.next"
            })
            .unwrap();
            a.reply("remote.classify", &json!({"ok":true,"kind":"hosterLink"}));
        }
        assert_eq!(a.action("add.start").unwrap().1["queueId"], 7);
        let mut queues = vec![json!({"id":8,"generation":"fallback","name":"Other"})];
        if let Some(g) = generation {
            queues.push(json!({"id":7,"generation":g,"name":"Renamed"}));
        }
        a.reply(
            "settings.changed",
            &json!({"revision":8,"queues":queues,"defaultQueueId":8}),
        );
        assert!(a.action("add.next").is_none());
        a.reply("remote.add", &json!({"ok":true}));
        assert!(a.rows[0].accepted);
        if generation == Some("original") {
            assert_eq!(a.action("add.next").unwrap().1["queueId"], 7);
        } else {
            assert!(a.action("add.next").is_none());
            assert!(!a.complete() && a.notice.contains("queue"));
            let (_, retry) = a.action("add.start").unwrap();
            assert_eq!(retry["queueId"], 8);
            assert_eq!(retry["input"], "https://files.test/2");
        }
    }
}

#[test]
fn configured_provider_gates_unchecked_urls_and_waits_for_review() {
    for managed in [false, true] {
        let mut a = Add::default();
        if managed {
            a.set_managed("NAS");
        }
        a.set_provider_configured(true);
        a.set_links("https://files.test/a?sig=signed\nhttps://files.test/b\nhttps://files.test/c");
        a.action("add.row.2");
        assert!(a.action("add.next").is_none());
        let (kind, request) = a.action("add.later").unwrap();
        assert_eq!(kind, "remote.classify");
        assert_eq!(
            request,
            json!({"text":"https://files.test/a?sig=signed","withFiles":false})
        );
        assert!(a.action("add.start").is_none());
        a.reply("remote.classify", &json!({"ok":true,"kind":"hosterLink"}));
        assert_eq!(
            a.action("add.next").unwrap().1["text"],
            "https://files.test/b"
        );
        a.reply(
            "remote.classify",
            &json!({"ok":true,"kind":"ordinaryLink","checkIncomplete":true}),
        );
        assert!(a.action("add.next").is_none());
        assert!(!a.rows[1].selected);
        a.action("add.review.direct");
        assert!(a.rows[1].selected);
        assert_eq!(a.action("add.later").unwrap().0, "remote.add");
        a.reply("remote.add", &json!({"ok":true}));
        let (kind, body) = a.action("add.next").unwrap();
        assert_eq!(kind, "job.add");
        assert_eq!(body["url"], "https://files.test/b");
        assert_eq!(body["startMode"], "later");
    }
}

#[test]
fn configured_single_never_probes_before_controlled_classification() {
    let mut a = Add::default();
    a.set_provider_configured(true);
    a.set_links("https://files.test/a");
    assert!(a.action("add.next").is_none());
    assert!(!a.can_auth());
    assert_eq!(a.action("add.check").unwrap().0, "remote.classify");
    a.reply("remote.classify", &json!({"ok":true,"kind":"undetermined"}));
    assert!(a.action("add.start").is_none());
    a.action("add.review.direct");
    assert_eq!(a.action("add.start").unwrap().0, "job.add");
}

#[test]
fn retry_failure_preserves_hosters_folders_and_their_boundaries() {
    for folder in [false, true] {
        let mut a = open("https://files.test/abc/report.pdf?sig=signed");
        a.action("add.review.check").unwrap();
        a.reply("remote.classify",&if folder {
            json!({"ok":true,"kind":"folderLink","provider":"provider","itemKind":"webdl","itemId":"42"})
        } else {json!({"ok":true,"kind":"hosterLink"})});
        if !folder {
            edit(&mut a, SITE, "site");
        }
        a.action("add.review.retry").unwrap();
        a.failed("remote.classify", "sensitive", false);
        a.action("add.review.direct");
        a.action("add.review.retry").unwrap();
        a.reply("remote.classify", &json!({"ok":true,"kind":"undetermined"}));
        a.action("add.review.direct");
        let (kind, body) = a.action("add.start").unwrap();
        assert_eq!(kind, "remote.add");
        if folder {
            assert_eq!(body["itemId"], "42");
            assert!(body.get("input").is_none());
        } else {
            assert_eq!(body["linkPassword"], "site");
        }
    }
    assert_eq!(
        password_target("https://files.test/private/report.pdf?sig=signed#fragment"),
        "files.test · report.pdf"
    );
    assert_eq!(
        password_target("https://files.test/private/opaqueKey"),
        "files.test · Hoster link"
    );
    assert_eq!(
        password_target("https://u:p@files.test/report.pdf"),
        "Hoster link"
    );
}

#[test]
fn managed_encoded_credential_keys_never_reach_checks_or_handoff() {
    let mut a = Add::default();
    a.set_managed("NAS");
    a.set_provider_configured(true);
    for key in [
        "%74ok%45n",
        "pass%77ord",
        "%41PI%5FKEY",
        "access%5ftoken",
        "refresh%5Ftoken",
        "authoriz%61tion",
        "%0atoken",
    ] {
        a.set_links(&format!("https://files.test/a?ok=1&{key}=hidden"));
        assert!(!a.input_text().contains("hidden"));
        assert!(a.action("add.check").is_none());
        assert!(a.action("add.start").is_none());
        a.action("add.review.open");
        assert!(a.action("add.review.check").is_none());
    }
    a.set_links("https://files.test/a?%73ig=s%20x");
    assert_eq!(
        a.action("add.check").unwrap().1["text"],
        "https://files.test/a?%73ig=s%20x"
    );
}

#[test]
fn edits_retire_probe_before_replacement_and_provider_changes_do_not_probe() {
    let mut a = Add::default();
    a.set_links("https://files.test/a");
    assert_eq!(a.action("add.next").unwrap().0, "file.metadata");
    a.set_links("https://files.test/b");
    assert!(a.take_retired_probe());
    assert!(!a.take_retired_probe());
    assert_eq!(
        a.action("add.next").unwrap().1["url"],
        "https://files.test/b"
    );
    a.set_provider_configured(true);
    assert!(a.take_retired_probe());
    a.reply("file.metadata", &json!({"ok":true,"addRefused":true}));
    assert!(!a.refused);
    assert!(a.action("add.next").is_none());
    assert_eq!(a.action("add.start").unwrap().0, "remote.classify");
}

#[test]
fn settings_preserve_queue_generation_custom_category_and_chosen_folder() {
    let mut a = Add::default();
    a.set_managed("NAS");
    a.set_links("https://files.test/a");
    let one = json!({"id":1,"name":"one","generation":"gen1"});
    let two = json!({"id":2,"name":"two","generation":"gen2"});
    let books = json!({"id":"books","name":"Books"});
    a.update_settings(&json!({"revision":2,"queues":[one,two],"defaultQueueId":1,
        "customCategories":[books],"favoriteFolders":[{"name":"A","path":"/a"}]}));
    a.action("add.queue");
    a.category = a.categories.len() - 1;
    a.action("add.favorites");
    a.action("add.choice.0");
    a.reply("settings.changed",&json!({"settings":{"revision":3,"queues":[two,one],"defaultQueueId":1,
        "customCategories":[{"id":"other1","name":"New"},books],"favoriteFolders":[{"name":"B","path":"/b"}]}}));
    assert_eq!(a.queues[a.queue].id, 2);
    assert_eq!(a.categories[a.category].0, "books");
    assert_eq!(a.destination(), Some("/a"));
    assert!(!a.choices.is_favorite(a.destination()));
    assert!(a.choices.is_favorite(Some("/b")));
    a.update_settings(&json!({"revision":2,"customCategories":[]}));
    assert_eq!(a.categories[a.category].0, "books");
    a.update_settings(
        &json!({"revision":4,"queues":[{"id":2,"name":"reused","generation":"new"},one],
        "defaultQueueId":1,"customCategories":[]}),
    );
    assert_eq!(a.queues[a.queue].id, 1);
    assert_eq!(a.category, 0);
    assert!(a.action("add.next").is_none());
}

#[test]
fn refreshed_infection_or_reused_id_requires_review_without_adding_new_files() {
    let mut a = open("magnet:?xt=urn:btih:123");
    a.action("add.review.check").unwrap();
    a.reply(
        "remote.classify",
        &json!({"ok":true,"kind":"magnet","files":[
            {"fileId":"1","relativePath":"root/a","size":2,"selectable":true},
            {"fileId":"2","relativePath":"root/b","size":3,"selectable":true},
            {"fileId":"3","relativePath":"root/c","size":4,"selectable":true}
        ]}),
    );
    a.action("add.review.files.open");
    a.action("add.review.files.done");
    a.action("add.review.retry").unwrap();
    a.reply(
        "remote.classify",
        &json!({"ok":true,"kind":"magnet","files":[
            {"fileId":"4","relativePath":"root/new","size":5,"selectable":true},
            {"fileId":"3","relativePath":"root/c","size":4,"selectable":true},
            {"fileId":"2","relativePath":"root/b","size":3,"selectable":true,"infected":true},
            {"fileId":"1","relativePath":"root/reused","size":2,"selectable":true}
        ]}),
    );
    assert!(a.action("add.start").is_none());
    assert!(a.review_state.panel == Panel::Files);
    a.action("add.review.files.tick:1"); // Infected b, first in display order.
    a.action("add.review.files.done");
    let (_, body) = a.action("add.start").unwrap();
    assert_eq!(body["selection"], "chosen");
    assert_eq!(body["fileIds"], json!(["3"]));
}

#[test]
fn known_unusable_files_never_fall_back_to_all() {
    let mut a = open("magnet:?xt=urn:btih:123");
    a.action("add.review.check").unwrap();
    a.reply(
        "remote.classify",
        &json!({"ok":true,"kind":"magnet","files":[
            {"fileId":"1","size":5,"relativePath":"unsafe","selectable":false}
        ]}),
    );
    a.action("add.review.files.open");
    assert!(a.review_state.panel == Panel::Files);
    a.action("add.review.files.later");
    assert!(a.review_state.panel == Panel::Files);
    a.action("add.review.files.back");
    assert!(a.action("add.start").is_none());
    assert_eq!(
        password_target("https://files.test/id/book%201.pdf?key=hidden"),
        "files.test · book 1.pdf"
    );
}

#[test]
fn mixed_known_files_send_only_selected_magnet_ids_or_torrent_paths() {
    let mut a = open("magnet:?xt=urn:btih:123\nC:\\data\\example.torrent\nhttps://files.test/a");
    let files = json!([
        {"selectable":true,"fileId":"1","relativePath":"root/a","size":5},
        {"selectable":false,"fileId":"2","relativePath":"unsafe","size":2},
        {"selectable":true,"fileId":"3","relativePath":"root/b","size":9},
        {"selectable":true,"infected":true,"fileId":"4","relativePath":"unsafe","size":12}
    ]);
    for (i, kind) in ["magnet", "torrentFile", "ordinaryLink"]
        .into_iter()
        .enumerate()
    {
        let request = a
            .action(if i == 0 {
                "add.review.check"
            } else {
                "add.next"
            })
            .unwrap();
        assert_eq!(request.1["withFiles"], i < 2);
        a.reply(
            "remote.classify",
            &json!({"ok":true,"kind":kind,"files":files}),
        );
    }
    for index in [1, 2] {
        assert!(a.action("add.start").is_none());
        assert!(a.review_state.panel == Panel::Files);
        a.action("add.review.files.toggle");
        a.action("add.review.files.done");
        assert!(a.review_state.panel == Panel::Files);
        a.action(&format!("add.review.files.tick:{index}"));
        a.action("add.review.files.done");
    }
    let (kind, body) = a.action("add.start").unwrap();
    assert_eq!(kind, "remote.add");
    assert_eq!(body["selection"], "chosen");
    assert_eq!(body["fileIds"], json!(["1"]));
    assert!(body.get("filePaths").is_none());
    a.reply("remote.add", &json!({"ok":true}));
    let (_, body) = a.action("add.next").unwrap();
    assert_eq!(body["filePaths"], json!([{"path":"root/b","size":9}]));
    assert!(body.get("fileIds").is_none());
    a.reply("remote.add", &json!({"ok":true}));
    let (kind, body) = a.action("add.next").unwrap();
    assert_eq!(kind, "job.add");
    assert!(body.get("selection").is_none());
}

#[test]
fn managed_check_is_explicit_and_retry_never_includes_passwords() {
    let mut a = open("https://files.test/path?sig=private");
    edit(&mut a, SITE, "local");
    a.set_managed("Home");
    assert!(a.fields[SITE].field.is_empty());
    a.action("add.review.open");
    assert!(a.action("add.next").is_none());
    let request = a.action("add.review.check").unwrap();
    assert_eq!(request.0, "remote.classify");
    assert_eq!(
        request.1,
        json!({"text":"https://files.test/path?sig=private","withFiles":false})
    );
    assert!(a.action("add.next").is_none());
    a.failed("remote.classify", "private", true);
    assert!(!a.notice.contains("private"));
    a.update_jobs(&[]);
    assert!(a.action("add.start").is_none());
    assert_eq!(a.action("add.review.retry").unwrap(), request);
    a.reply(
        "remote.classifyResult",
        &json!({"ok":true,"kind":"hosterLink"}),
    );
    a.action("add.review.direct");
    edit(&mut a, SITE, "should not send");
    let (kind, body) = a.action("add.later").unwrap();
    assert_eq!(kind, "remote.add");
    assert!(body.get("linkPassword").is_none());
    assert_eq!(body["startMode"], "later");
    a.failed("remote.add", "private", true);
    a.reply("jobs.snapshot", &json!({"jobs":[]}));
    assert!(a.action("add.start").is_none());
}

#[test]
fn mixed_batch_routes_only_matching_secrets_and_never_replays_accepted_rows() {
    let mut a = open(
        "https://a.test/1\nhttps://a.test/2\nhttps://b.test/f\nmagnet:?xt=urn:btih:123\nhttps://d.test/x",
    );
    for (n,answer) in [
        json!({"kind":"hosterLink","ok":true}),
        json!({"kind":"hosterLink","ok":true}),
        json!({"kind":"folderLink","ok":true,"provider":"provider","itemKind":"webdl","itemId":"42"}),
        json!({"kind":"magnet","ok":true}),
        json!({"kind":"undetermined","ok":true}),
    ].into_iter().enumerate() {
        assert_eq!(a.action(if n==0 {"add.review.check"} else {"add.next"}).unwrap().0,"remote.classify");
        assert!(a.action("add.start").is_none());
        a.reply("remote.classify",&answer);
    }
    a.action("add.review.direct");
    a.action("add.review.later");
    for _ in 0..4 {
        a.action("add.review.prev");
    }
    edit(&mut a, SITE, " site ");
    edit(&mut a, ARCHIVE, "archive");
    a.action("add.review.next");
    edit(&mut a, SITE, "second");
    let (kind, first) = a.action("add.start").unwrap();
    assert_eq!(kind, "remote.add");
    assert_eq!(first["linkPassword"], " site ");
    assert_eq!(first["archivePassword"], "archive");
    assert!(a.action("add.next").is_none());
    a.reply("remote.add", &json!({"ok":true}));
    let (_, second) = a.action("add.next").unwrap();
    assert_eq!(second["linkPassword"], "second");
    assert!(second.get("archivePassword").is_none());
    a.reply("remote.add", &json!({"ok":false}));
    let (_, folder) = a.action("add.next").unwrap();
    assert_eq!(
        folder,
        json!({"provider":"provider","itemKind":"webdl","itemId":"42","destination":null,"selection":"ask","approveUncached":true,"startMode":"startNow","queueId":0})
    );
    a.reply("remote.add", &json!({"ok":true}));
    let (_, magnet) = a.action("add.next").unwrap();
    assert_eq!(magnet["selection"], "ask");
    assert!(magnet.get("linkPassword").is_none());
    a.reply("remote.add", &json!({"ok":true}));
    let (kind, direct) = a.action("add.next").unwrap();
    assert_eq!(kind, "job.add");
    assert!(direct["packageKey"].is_null());
    assert!(!direct.to_string().contains("Password"));
    a.reply("job.add", &json!({"accepted":true}));
    let (_, retry) = a.action("add.start").unwrap();
    assert_eq!(retry["input"], "https://a.test/2");
    assert!(retry.get("linkPassword").is_none());
}

#[test]
fn package_secret_requires_host_key_and_exact_membership() {
    for valid in [false, true] {
        let mut a = open("https://files.test/[1-2]");
        edit(&mut a, PACKAGE, "extract");
        let (_, first) = a.action("add.start").unwrap();
        assert!(!first.to_string().contains("extract"));
        a.reply("job.add", &json!({"accepted":true,"job":{"id":"a"}}));
        let (_, second) = a.action("add.next").unwrap();
        assert_eq!(first["packageKey"], second["packageKey"]);
        a.reply("job.add", &json!({"accepted":true,"job":{"id":"b"}}));
        assert_eq!(a.action("add.next").unwrap().0, "settings.get");
        assert!(a.action("add.next").is_none());
        let key = format!("batch:{}", first["packageKey"].as_str().unwrap());
        a.reply("settings.get",&json!({"ok":true,"settings":{"downloadGroups":[{"key":key,"id":"group","jobIds":["a",if valid {"b"} else {"other"}]}]}}));
        if valid {
            assert_eq!(
                a.action("add.next").unwrap(),
                (
                    "archive.setPassword".into(),
                    json!({"packageId":"group","password":"extract"})
                )
            );
            a.reply("archive.setPassword", &json!({"ok":true}));
            assert!(a.complete());
        } else {
            assert!(a.action("add.next").is_none());
            assert!(!a.complete());
        }
        assert!(a.fields[PACKAGE].field.is_empty());
    }
}

#[test]
fn category_creation_uses_fresh_revision_and_waits_for_confirmation() {
    let mut a = open("https://files.test/a");
    a.action("add.review.category");
    edit(&mut a, CATEGORY, " Books ");
    edit(&mut a, EXTENSIONS, "epub, pdf;mobi");
    edit(&mut a, DEST, r"C:\Books");
    assert_eq!(a.action("add.review.create").unwrap().0, "settings.get");
    a.reply(
        "settings.get",
        &json!({"ok":true,"settings":{"revision":9,"customCategories":[],"unknown":17}}),
    );
    let (kind, p) = a.action("add.next").unwrap();
    assert_eq!(kind, "settings.update");
    assert_eq!(p["expectedRevision"], 9);
    assert_eq!(p["settings"]["unknown"], 17);
    let c = &p["settings"]["customCategories"][0];
    assert_eq!(c["extensions"], json!(["epub", "pdf", "mobi"]));
    assert_eq!(c["destinationDirectory"], r"C:\Books");
    assert!(a.action("add.start").is_none());
    a.reply(
        "settings.update",
        &json!({"ok":true,"settings":p["settings"]}),
    );
    assert_eq!(a.action("add.start").unwrap().1["categoryId"], c["id"]);
}

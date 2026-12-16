use super::*;

fn dialog(id: &str, jobs: &[Value], groups: &[Value]) -> JobTools {
    let mut t = JobTools::default();
    assert!(
        t.open(
            id,
            &json!({"capabilities":["folders","jobs","moveSourceGuard"]}),
            &json!({}),
            jobs,
            groups,
            jobs.len()
        )
        .is_none()
    );
    t
}

#[test]
fn rename_selects_stem_and_keeps_edits_on_refusal() {
    let mut t = dialog(
        "moveRename",
        &[json!({"id":"a","state":"completed","finalFilePath":"/résumé.tar.gz"})],
        &[],
    );
    assert_eq!(t.fields[0].field.field().selected_text(), "résumé.tar");
    t.fields[0].field.field_mut().insert("new");
    assert_eq!(t.action("jt.browse").unwrap().1, json!({"path":"/"}));
    t.reply(
        "folders.browseResult",
        &json!({"ok":true,"roots":["/data"],"path":"/"}),
    );
    assert!(t.action("jt.apply").is_none());
    assert_eq!(t.action("jt.dir:0").unwrap().1, json!({"path":"/data"}));
    t.reply("folders.browseResult", &json!({"ok":true,"path":"/data"}));
    t.action("jt.use");
    assert_eq!(
        t.action("jt.apply").unwrap().1,
        json!({"jobId":"a","newFilePath":"/data/new.gz","expectedSourcePath":"/résumé.tar.gz"})
    );
    t.reply(
        "job.actionResult",
        &json!({"ok":false,"error":"https://private/secret"}),
    );
    assert!(!t.error.contains("secret"));
    assert_eq!(t.fields[0].field.text(), "new.gz");
    assert_eq!(target("C:\\", "a.txt").unwrap(), "C:\\a.txt");
    assert!(target("C:\\", "..\\a.txt").is_err());
    assert!(target("/data", "../a").is_err());
}

#[test]
fn redownload_never_offers_route_review_for_hidden_or_authenticated_inputs() {
    for url in [
        "https://a.example/f?token=***",
        "https://user:pass@a.example/f",
        "remote://a/f",
    ] {
        let job =
            json!({"id":"a","url":url,"state":"completed","destinationDirectory":"C:/folder"});
        let mut t = dialog("redownload", std::slice::from_ref(&job), &[]);
        t.offer_routes(&job);
        assert!(t.action("jt.routes").is_none());
        assert!(t.take_review().is_none());
    }
}

#[test]
fn redownload_requires_confirmation_and_never_resends_url() {
    for job in [
        json!({"id":"a","state":"paused"}),
        json!({"id":"a","state":"failed","addressHidden":true}),
        json!({"id":"a","state":"completed","url":"remote://provider"}),
    ] {
        assert!(
            dialog("redownload", &[job], &[])
                .action("jt.apply")
                .is_none()
        );
    }
    let mut t = dialog(
        "redownload",
        &[json!({"id":"a","state":"completed","url":"https://private/secret"})],
        &[],
    );
    assert_eq!(t.focus, "jt.cancel");
    assert_eq!(
        t.action("jt.apply"),
        Some(("job.redownload".into(), json!({"jobId":"a"})))
    );
    assert!(t.action("jt.apply").is_none());
    t.reply("job.actionResult", &json!({"ok":true,"job":{"id":"new"}}));
    assert!(!t.visible());
}

#[test]
fn outside_roots_guides_to_picker_without_losing_move_edits() {
    let mut t = dialog(
        "moveRename",
        &[json!({"id":"a","state":"completed","finalFilePath":"/old/a.zip"})],
        &[],
    );
    t.fields[0].field.field_mut().insert("edited");
    t.fields[1].field.field_mut().set_text("/other");
    for back in [true, false] {
        assert_eq!(
            t.action("jt.apply").unwrap().1["newFilePath"],
            "/other/edited.zip"
        );
        t.reply(
            "job.actionResult",
            &json!({"ok":false,"errorCode":"outside_roots","error":"private"}),
        );
        assert_eq!(t.focus, "jt.roots");
        assert!(!t.error.contains("private"));
        assert!(t.action("jt.apply").is_none());
        if back {
            t.action("jt.cancel");
        }
    }
    assert_eq!(
        t.action("jt.roots"),
        Some(("folders.browse".into(), json!({"path":null})))
    );
    t.reply(
        "folders.browseResult",
        &json!({"ok":true,"roots":["/allowed"]}),
    );
    assert_eq!(t.action("jt.dir:0").unwrap().1["path"], "/allowed");
    t.reply(
        "folders.browseResult",
        &json!({"ok":true,"path":"/allowed"}),
    );
    t.action("jt.use");
    assert_eq!(
        t.action("jt.apply").unwrap().1,
        json!({"jobId":"a","newFilePath":"/allowed/edited.zip","expectedSourcePath":"/old/a.zip"})
    );
}

#[test]
fn one_package_row_cannot_regroup_its_expanded_members() {
    let mut t = JobTools::default();
    t.open(
        "group",
        &json!({"capabilities":["jobs"]}),
        &json!({}),
        &[json!({"id":"a","fileName":"a.rar"}), json!({"id":"b"})],
        &[json!({"id":"g","jobIds":["a","b"]})],
        1,
    );
    assert!(t.blocked);
    assert!(t.action("jt.apply").is_none());
}

#[test]
fn category_report_pages_snapshot_names_and_stops_on_unknown_result() {
    let jobs: Vec<_> = (0..9)
        .map(|i| json!({"id":i.to_string(),"fileName":format!("file{i}")}))
        .collect();
    for interrupted in [true, false] {
        let mut t = dialog("changeCategory", &jobs, &[]);
        t.action("jt.next");
        t.action("jt.choice:5");
        t.action("jt.apply").unwrap();
        for (i, job) in jobs.iter().enumerate() {
            if i > 0 {
                assert_eq!(t.take_request().unwrap().1["jobId"], job["id"]);
            }
            if interrupted && i == 7 {
                t.reply("protocol.error", &json!({"error":"private"}));
                break;
            }
            t.reply(
                "job.actionResult",
                &json!({"ok":i==1,"error":"private","job":{"id":job["id"],"fileName":"private"}}),
            );
        }
        assert!(t.blocked);
        assert_eq!(t.start, 0);
        assert_eq!(t.category_failures.len(), if interrupted { 7 } else { 8 });
        assert_eq!(t.category_failures[1], "Failed · #3  file2");
        assert!(!t.category_failures.join("").contains("private"));
        assert_eq!(
            t.category_failures.last().unwrap().contains("unknown"),
            interrupted
        );
        t.action("jt.next");
        assert_eq!(t.start, view::PAGE);
        assert!(t.action("jt.apply").is_none());
        assert!(t.take_request().is_none());
    }
}

#[test]
fn package_actions_keep_exact_membership() {
    let jobs = [
        json!({"id":"a","fileName":"archive.part02.rar"}),
        json!({"id":"b"}),
    ];
    let groups = [json!({"id":"g","name":"Old","jobIds":["a","b"]})];
    let mut t = dialog("group", &jobs, &groups);
    assert_eq!(
        t.action("jt.apply").unwrap().1,
        json!({"action":"create","jobIds":["a","b"],"name":"archive"})
    );
    let mut t = dialog("ungroup", &jobs, &groups);
    assert_eq!(
        t.action("jt.apply").unwrap().1,
        json!({"action":"detach","groupId":"g","jobIds":["a","b"]})
    );
    let mut t = dialog("renamePackage", &jobs, &groups);
    t.fields[0].field.field_mut().set_text("New");
    assert_eq!(
        t.action("jt.apply").unwrap().1,
        json!({"action":"rename","groupId":"g","name":"New"})
    );
}

#[test]
fn mixed_priority_and_cancelled_batch_ignore_late_results() {
    let jobs = [
        json!({"id":"a","state":"completed"}),
        json!({"id":"b","state":"paused"}),
    ];
    let mut t = dialog("priority", &jobs, &[]);
    t.action("jt.choice:2");
    assert_eq!(
        t.action("jt.apply").unwrap().1,
        json!({"jobId":"b","priority":-1})
    );
    t.reply("job.actionResult", &json!({"ok":true,"job":{"id":"a"}}));
    assert!(t.pending.is_some());
    t.reply("job.actionResult", &json!({"ok":true,"job":{"id":"b"}}));
    assert!(!t.visible());
    let mut t = dialog("changeCategory", &jobs, &[]);
    assert_eq!(
        t.action("jt.apply").unwrap().1,
        json!({"jobId":"a","categoryId":""})
    );
    assert!(t.take_request().is_none());
    t.action("jt.cancel");
    t.reply("job.actionResult", &json!({"ok":true}));
    assert!(t.take_request().is_none());
    assert!(!t.visible());
}

#[test]
fn conditional_queue_batch_preserves_both_generations_and_unqueued_guard() {
    let hello = json!({"capabilities":["jobs","queueIdentity","queueConditionalMove","queueUnqueuedPrecondition"]});
    let mut settings = json!({"queues":[{"id":0,"name":"A","generation":"11111111-1111-1111-1111-111111111111"},{"id":1,"name":"B","generation":"22222222-2222-2222-2222-222222222222"}]});
    let jobs = [
        json!({"id":"a","isQueued":true,"queueId":0}),
        json!({"id":"b","isQueued":false}),
    ];
    let mut t = JobTools::default();
    t.open("detachQueue", &hello, &settings, &jobs, &[], jobs.len());
    let req = t.action("jt.apply").unwrap().1;
    assert_eq!(
        req,
        json!({"jobId":"a","detach":true,"expectedQueueId":0,"expectedSourceQueueGeneration":settings["queues"][0]["generation"]})
    );
    t.reply("job.actionResult", &json!({"ok":true}));
    t.open("assignQueue", &hello, &settings, &jobs, &[], jobs.len());
    t.action("jt.choice:1");
    let old = settings["queues"][1]["generation"].clone();
    settings["queues"][1]["generation"] = json!("replacement");
    let req = t.action("jt.apply").unwrap().1;
    assert_eq!(
        req["expectedSourceQueueGeneration"],
        settings["queues"][0]["generation"]
    );
    assert_eq!(req["expectedDestinationQueueGeneration"], old);
    t.reply("job.actionResult", &json!({"ok":false}));
    let req = t.take_request().unwrap().1;
    assert_eq!(
        req,
        json!({"jobId":"b","detach":false,"queueId":1,"expectedUnqueued":true,"expectedDestinationQueueGeneration":old})
    );
    t.reply("job.actionResult", &json!({"ok":true}));
    assert!(t.blocked);
    assert!(t.action("jt.apply").is_none());
}

fn assert_package_eligibility(
    mode: &str,
    hello: &Value,
    jobs: &[Value],
    groups: &[Value],
    expected: Result<(), &'static str>,
) {
    assert_eq!(
        package_menu_eligibility(mode, hello, jobs, groups).map(|_| ()),
        expected
    );
    if mode == "renamePackage" {
        assert_eq!(
            package_menu_eligibility("ungroup", hello, jobs, groups) == Ok(true),
            expected.is_ok()
        );
    }
    let mut t = JobTools::default();
    assert!(
        t.open(mode, hello, &json!({}), jobs, groups, jobs.len())
            .is_none()
    );
    match expected {
        Ok(()) => {
            assert!(!t.blocked);
            assert!(t.error.is_empty());
        }
        Err(reason) => {
            assert!(t.blocked);
            assert_eq!(t.error, reason);
            assert!(t.action("jt.apply").is_none());
        }
    }
}

#[test]
fn package_menu_eligibility_mirrors_prepare_for_valid_and_mixed_selections() {
    let hello = json!({"capabilities":["jobs"]});
    let a = json!({"id":"a"});
    let b = json!({"id":"b"});
    let c = json!({"id":"c"});
    let single_group = [json!({"id":"g1","name":"One","jobIds":["a","b"]})];
    let two_groups = [
        json!({"id":"g1","name":"One","jobIds":["a"]}),
        json!({"id":"g2","name":"Two","jobIds":["b"]}),
    ];

    // Full and partial single-package selections are valid for both actions.
    for selection in [vec![a.clone(), b.clone()], vec![a.clone()]] {
        assert_package_eligibility("ungroup", &hello, &selection, &single_group, Ok(()));
        assert_package_eligibility("renamePackage", &hello, &selection, &single_group, Ok(()));
    }

    // Mixed grouped + ungrouped selection: ungroup is allowed, renamePackage is blocked.
    let mixed_ungrouped = [a.clone(), c.clone()];
    assert_package_eligibility("ungroup", &hello, &mixed_ungrouped, &single_group, Ok(()));
    assert_package_eligibility(
        "renamePackage",
        &hello,
        &mixed_ungrouped,
        &single_group,
        Err("Select downloads from a single package."),
    );

    // Mixed across multiple packages: ungroup is allowed, renamePackage is blocked.
    let multi_package = [a.clone(), b.clone()];
    assert_package_eligibility("ungroup", &hello, &multi_package, &two_groups, Ok(()));
    assert_package_eligibility(
        "renamePackage",
        &hello,
        &multi_package,
        &two_groups,
        Err("Select downloads from a single package."),
    );

    // Mixed across multiple packages plus an ungrouped item.
    let multi_plus_ungrouped = [a.clone(), b.clone(), c.clone()];
    assert_package_eligibility(
        "ungroup",
        &hello,
        &multi_plus_ungrouped,
        &two_groups,
        Ok(()),
    );
    assert_package_eligibility(
        "renamePackage",
        &hello,
        &multi_plus_ungrouped,
        &two_groups,
        Err("Select downloads from a single package."),
    );

    // Unrelated malformed group without selected members does not block a valid match.
    let with_unrelated_bad = [
        json!({"id":"","jobIds":["other"]}),
        json!({"id":"g1","name":"One","jobIds":["a"]}),
    ];
    assert_package_eligibility(
        "ungroup",
        &hello,
        std::slice::from_ref(&a),
        &with_unrelated_bad,
        Ok(()),
    );
    assert_package_eligibility(
        "renamePackage",
        &hello,
        std::slice::from_ref(&a),
        &with_unrelated_bad,
        Ok(()),
    );

    // Works directly with filtered iterators like desktop.rs's selection filter.
    let all = [a, b, c];
    let selected_ids = HashSet::from(["a"]);
    let selected = |j: &&Value| j["id"].as_str().is_some_and(|id| selected_ids.contains(id));
    assert_eq!(
        package_menu_eligibility(
            "renamePackage",
            &hello,
            all.iter().filter(selected),
            &single_group,
        ),
        Ok(true)
    );
}

#[test]
fn package_menu_eligibility_rejects_missing_membership_and_corrupt_groups() {
    let hello = json!({"capabilities":["jobs"]});
    let jobs = [json!({"id":"a"})];

    // No groups or no matching group membership.
    for groups in [
        vec![],
        vec![json!({"id":"g1","name":"Other","jobIds":["other"]})],
        vec![json!({"id":"g1","name":"Empty"})],
    ] {
        assert_package_eligibility(
            "ungroup",
            &hello,
            &jobs,
            &groups,
            Err("Select downloads that belong to a package."),
        );
        assert_package_eligibility(
            "renamePackage",
            &hello,
            &jobs,
            &groups,
            Err("Select downloads from a single package."),
        );
    }

    // Missing/empty group ID or duplicate membership across/within groups.
    for groups in [
        vec![json!({"id":"","name":"Broken","jobIds":["a"]})],
        vec![json!({"name":"MissingId","jobIds":["a"]})],
        vec![
            json!({"id":"g1","name":"One","jobIds":["a"]}),
            json!({"id":"g2","name":"Two","jobIds":["a"]}),
        ],
        vec![json!({"id":"g1","name":"Dup","jobIds":["a","a"]})],
    ] {
        for mode in ["ungroup", "renamePackage"] {
            assert_package_eligibility(
                mode,
                &hello,
                &jobs,
                &groups,
                Err("Package membership changed. Refresh and try again."),
            );
        }
    }
}

#[test]
fn package_menu_eligibility_rejects_torrents_bad_selection_and_missing_capability() {
    let hello = json!({"capabilities":["jobs"]});
    let groups = [json!({"id":"g1","name":"One","jobIds":["a","t"]})];
    let normal = json!({"id":"a"});
    let torrent = json!({"id":"t","torrent":{"infoHash":"abc"}});

    // Missing jobs capability.
    for bad_hello in [json!({}), json!({"capabilities":["remote"]})] {
        for mode in ["ungroup", "renamePackage"] {
            assert_package_eligibility(
                mode,
                &bad_hello,
                std::slice::from_ref(&normal),
                &groups,
                Err("This host does not offer download controls."),
            );
        }
    }

    // Empty selection.
    for mode in ["ungroup", "renamePackage"] {
        assert_package_eligibility(mode, &hello, &[], &groups, Err("Select a download first."));
    }

    // Empty/missing or duplicate job IDs (including precedence over torrents).
    for bad_jobs in [
        vec![json!({})],
        vec![json!({"id":""})],
        vec![normal.clone(), normal.clone()],
        vec![torrent.clone(), json!({"id":"t"})],
    ] {
        for mode in ["ungroup", "renamePackage"] {
            assert_package_eligibility(
                mode,
                &hello,
                &bad_jobs,
                &groups,
                Err("Refresh the selection before trying again."),
            );
        }
    }

    // Torrents (alone or mixed with normal grouped downloads, and taking precedence over corrupt groups).
    let ungrouped_torrent = json!({"id":"u","torrent":{}});
    let corrupt_groups = [json!({"id":"","jobIds":["t"]})];
    for (selection, g) in [
        (vec![torrent.clone()], &groups[..]),
        (vec![normal.clone(), torrent.clone()], &groups[..]),
        (vec![normal.clone(), ungrouped_torrent], &groups[..]),
        (vec![torrent], &corrupt_groups[..]),
    ] {
        for mode in ["ungroup", "renamePackage"] {
            assert_package_eligibility(
                mode,
                &hello,
                &selection,
                g,
                Err("This action is unavailable for torrents."),
            );
        }
    }

    // Unsupported action names are rejected cleanly.
    for mode in ["group", "delete", ""] {
        assert_eq!(
            package_menu_eligibility(mode, &hello, std::slice::from_ref(&normal), &groups),
            Err("Select an action.")
        );
    }
}

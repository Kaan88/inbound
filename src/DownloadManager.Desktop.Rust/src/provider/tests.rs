use super::*;

#[test]
fn waiting_retry_is_explicit_and_password_is_consumed() {
    let mut p = Provider::default();
    let held = json!({"id":"h","provider":"torbox","state":"intended","heldForApproval":true,"approvalNeeded":true});
    let failed =
        json!({"id":"f","provider":"torbox","state":"failed","failureKind":"linkPasswordRequired"});
    let jobs = [held, failed];
    assert_eq!(
        p.open("provider:waiting:enter:h", &Value::Null, &jobs),
        Some((
            "remote.retry".into(),
            json!({"jobId":"h","approveUncached":true})
        ))
    );
    assert_eq!(
        p.open("provider:waiting:retry:f", &Value::Null, &jobs),
        Some(("remote.retry".into(), json!({"jobId":"f"})))
    );
    assert!(
        p.open("provider:waiting:enter:f", &Value::Null, &jobs)
            .is_none()
    );
    assert!(p.fields[PASSWORD].field.is_secret());
    assert!(p.action("provider.submit").is_none());
    p.fields[PASSWORD].field.set_text(" example ");
    p.action("provider.archives");
    let mut changed = jobs[1].clone();
    changed["hasArchivePassword"] = true.into();
    p.reply("remote.changed", &json!({"job":changed}));
    let (kind, body) = p.action("provider.submit").unwrap();
    assert_eq!(kind, "remote.retry");
    assert!(body["linkPassword"] == " example " && body["linkPasswordForArchives"] == false);
    assert!(p.fields[PASSWORD].field.text().is_empty());
    p.reply(
        "remote.actionResult",
        &json!({"ok":false,"error":" example "}),
    );
    assert!(!p.notice.contains("example"));
    assert!(p.action("provider.submit").is_none());
}

#[test]
fn destructive_prompts_cannot_be_interchanged_or_retargeted() {
    let mut p = Provider::default();
    let jobs = [json!({"provider":"torbox","id":"q","state":"waiting","stage":"queued"})];
    p.open("provider:waiting:remove:q", &Value::Null, &jobs);
    assert!(p.action("provider.confirm-dequeue").is_none());
    assert!(p.action("provider.next").is_none());
    assert_eq!(
        p.action("provider.confirm-remove"),
        Some(("remote.remove".into(), json!({"jobId":"q"})))
    );
    p.open("provider:waiting:dequeue:q", &Value::Null, &jobs);
    assert!(p.action("provider.confirm").is_none());
    p.action("provider.cancel");
    assert!(p.action("provider.confirm-dequeue").is_none());
    p.open("provider:waiting:dequeue:q", &Value::Null, &jobs);
    assert_eq!(
        p.action("provider.confirm-dequeue"),
        Some((
            "remote.deleteRemote".into(),
            json!({"jobId":"q","confirmed":true})
        ))
    );
    p.open("provider:waiting:dequeue:q", &Value::Null, &jobs);
    let mut started = jobs[0].clone();
    started["itemId"] = "active".into();
    p.reply("remote.changed", &json!({"job":started}));
    assert!(p.action("provider.confirm-dequeue").is_none());
    p.open("provider:waiting:erase:q", &Value::Null, &[started]);
    assert!(p.action("provider.confirm-dequeue").is_none());
    assert_eq!(
        p.action("provider.confirm-erase").unwrap().0,
        "remote.deleteRemote"
    );
}

#[test]
fn choices_follow_display_order_skip_changed_rows_and_stop_on_cancel() {
    let mut p = Provider::default();
    let jobs=["a","b","c"].map(|id|json!({"provider":"torbox","id":id,"state":"awaitingSelection","selectedFileIds":["2"]}));
    assert_eq!(
        p.open("provider:waiting:choose:c,b,a", &Value::Null, &jobs),
        Some(("remote.files".into(), json!({"jobId":"c"})))
    );
    p.reply(
        "remote.filesResult",
        &json!({"ok":true,"files":item("c")["files"]}),
    );
    assert!(p.action("provider.next").is_none());
    assert_eq!(
        p.action("provider.selected").unwrap().1,
        json!({"jobId":"c","all":false,"fileIds":["2"]})
    );
    p.reply("remote.changed", &json!({"change":"removed","jobId":"b"}));
    p.reply("remote.actionResult", &json!({"ok":true}));
    assert_eq!(p.action("provider.next").unwrap().1, json!({"jobId":"a"}));
    p.action("provider.cancel");
    p.reply("remote.filesResult", &json!({"ok":true}));
    assert!(!p.visible());
    assert_eq!(
        p.open("provider:waiting:take-all:b,a", &Value::Null, &jobs)
            .unwrap()
            .1,
        json!({"jobId":"b","all":true})
    );
    p.reply("remote.actionResult", &json!({"ok":true}));
    assert_eq!(
        p.action("provider.next").unwrap().1,
        json!({"jobId":"a","all":true})
    );
}

#[test]
fn added_returns_to_exact_item_and_resolves_local_members() {
    let mut p = catalog(&[]);
    p.action("provider.row:1");
    p.action("provider.download");
    let jobs = [
        json!({"id":"j","kind":"torrents","provider":"torbox","itemId":"second","state":"localStarted","packageId":"g"}),
    ];
    p.reply("remote.addResult", &json!({"ok":true,"job":jobs[0]}));
    let added = p.take_added().unwrap();
    assert_eq!(added.message, "Added 2 files from second");
    let groups = [json!({"id":"g","jobIds":["a","b"]})];
    let targets = list_targets(&added.job_id, &jobs, &groups);
    assert_eq!(targets, ["a", "b"]);
    assert_eq!(catalog_job(&targets, &jobs, &groups), Some("j"));
    assert_eq!(
        catalog_job(&["a".into(), "other".into()], &jobs, &groups),
        None
    );
    p.open(&added.back(), &Value::Null, &[]);
    p.reply(
        "remote.item.result",
        &json!({"ok":true,"items":[item("first"),item("second")]}),
    );
    assert_eq!(p.row().unwrap().id(), "second");
}

#[test]
fn marquee_replaces_or_extends_safe_choices_and_layout_survives_reopening() {
    use mdshared_ui::host::Button;
    let mut p = catalog(&[]);
    p.tree_rect = Some(Rect::new(0., 0., 300., 200.));
    for (y, ctrl, expected) in [(54., false, vec!["1"]), (79., true, vec!["1", "2"])] {
        p.tree_input(
            &Event::Press {
                x: 90.,
                y,
                button: Button::Left,
                clicks: 1,
            },
            ctrl,
        );
        assert!(p.tree_input(
            &Event::PointerMove {
                x: 110.,
                y: y + 10.
            },
            ctrl
        ));
        p.tree_input(
            &Event::Release {
                x: 110.,
                y: y + 10.,
                button: Button::Left,
            },
            ctrl,
        );
        assert_eq!(p.row().unwrap().tree.chosen(), expected);
    }
    p.action("provider.sort:3");
    p.action("provider.columns");
    p.action("provider.column:1");
    p.action("provider.cancel");
    p.header = Some(Rect::new(0., 0., 900., 28.));
    p.grips.push((Rect::new(410., 0., 8., 28.), 2));
    assert!(p.header_input(&Event::Press {
        x: 415.,
        y: 10.,
        button: Button::Left,
        clicks: 1
    }));
    p.header_input(&Event::PointerMove { x: 435., y: 10. });
    p.header_input(&Event::Release {
        x: 435.,
        y: 10.,
        button: Button::Left,
    });
    p.close();
    p.open("torbox", &Value::Null, &[]);
    assert_eq!(p.table.sort, Some((3, false)));
    assert!(!p.table.visible(1));
    assert_eq!(p.table.widths(900.)[2], 170.);
}

#[test]
fn deep_link_uses_remote_id_then_exact_kind_and_item() {
    let mut p = Provider::default();
    let jobs = [
        json!({"id":"other","provider":"torbox","kind":"torrents","itemId":"wanted"}),
        json!({"id":"target","provider":"torbox","kind":"webdl","itemId":"wanted","state":"waiting"}),
    ];
    let (command, request) = p.open("provider:target", &json!({}), &jobs).unwrap();
    assert_eq!(command, "remote.item.get");
    assert_eq!(request["kind"], "webdl");
    p.reply(
        "remote.item.result",
        &json!({"ok":true,"items":[
            {"provider":"torbox","kind":"webdl","itemId":"target"},
            item("wanted"),
            {"provider":"torbox","kind":"webdl","itemId":"wanted"}
        ]}),
    );
    assert_eq!(p.row().unwrap().id(), "wanted");
    assert_eq!(p.current().selected, Some(1));
    assert_eq!(p.action("provider.download").unwrap().1["jobId"], "target");
}

#[test]
fn deep_link_missing_item_never_substitutes_first_row() {
    let mut p = Provider::default();
    let job = json!({"id":"j","provider":"torbox","kind":"usenet","itemId":"wanted"});
    let (_, request) = p
        .open("provider:j", &json!({}), std::slice::from_ref(&job))
        .unwrap();
    assert_eq!(request["kind"], "usenet");
    p.reply(
        "remote.item.result",
        &json!({"ok":true,"items":[{"provider":"torbox","kind":"usenet","itemId":"other"}]}),
    );
    p.reply("remote.listResult", &json!({"ok":true,"jobs":[job]}));
    assert!(p.row().is_none());
    assert!(p.target_note().contains("refresh"));
    assert!(p.action("provider.download").is_none());
    p.action("provider.delete");
    assert!(!p.modal());
    p.action("provider.row:0");
    assert_eq!(p.row().unwrap().id(), "other");
    assert_eq!(p.target_note(), "");
}

#[test]
fn deep_link_missing_job_and_pending_submission() {
    let mut p = Provider::default();
    assert!(p.open("provider:gone", &json!({}), &[]).is_none());
    assert!(p.visible() && !p.notice.is_empty() && p.row().is_none());
    let mut job = json!({"id":"j","provider":"torbox","kind":"torrents","state":"submitting"});
    p.open("provider:j", &json!({}), std::slice::from_ref(&job));
    p.reply(
        "remote.item.result",
        &json!({"ok":true,"items":[item("other"),item("later")]}),
    );
    assert!(p.row().is_none());
    assert!(p.target_note().contains("assigned"));
    job["itemId"] = json!("later");
    p.reply("remote.changed", &json!({"change":"job","job":job}));
    assert_eq!(p.row().unwrap().id(), "later");
    p.reply("remote.changed", &json!({"change":"removed","jobId":"j"}));
    assert!(p.row().is_none());
}

#[test]
fn targeted_lookup_beyond_first_page_preserves_catalog_offset() {
    let mut p = Provider::default();
    let job = json!({"id":"j","provider":"torbox","kind":"torrents","itemId":"late"});
    p.open("provider:j", &json!({}), &[job]);
    p.reply(
        "remote.item.result",
        &json!({"ok":true,"hasMore":true,"items":[item("first")]}),
    );
    assert!(p.row().is_none());
    assert_eq!(
        p.action("provider.next").unwrap().1,
        json!({"provider":"torbox","kind":"torrents","itemId":"late"})
    );
    p.reply(
        "remote.item.result",
        &json!({"ok":true,"items":[item("late")]}),
    );
    assert_eq!(p.row().unwrap().id(), "late");
    assert_eq!(p.action("provider.more").unwrap().1["offset"], 1);
    p.reply(
        "remote.item.result",
        &json!({"ok":true,"items":[item("late"),item("third")]}),
    );
    assert_eq!(p.current().rows.len(), 3);
    assert_eq!(p.row().unwrap().id(), "late");
}

#[test]
fn local_progress_only_follows_package_membership() {
    let remote = json!({"id":"remote","provider":"torbox","kind":"torrents","itemId":"first","state":"localStarted","packageId":"package"});
    let mut p = catalog(std::slice::from_ref(&remote));
    p.reply("jobs.snapshot",&json!({
        "settings":{"downloadGroups":[{"id":"package","jobIds":["a","b"]},{"id":"remote","jobIds":["remote"]}]},
        "jobs":[
            {"id":"remote","state":"completed"},
            {"id":"first","state":"completed"},
            {"id":"a","state":"completed","receivedBytes":0,"totalBytes":100},
            {"id":"b","state":"downloading","receivedBytes":20,"totalBytes":300}
        ]
    }));
    assert_eq!(p.local.progress(&remote).unwrap().tag, "On list · 30%");
    p.reply(
        "job.event",
        &json!({"eventType":"removed","job":{"id":"remote"}}),
    );
    assert_eq!(p.locked().unwrap()["id"], "remote");
    p.reply("job.event",&json!({"eventType":"updated","job":{"id":"b","state":"paused","receivedBytes":300,"totalBytes":300}}));
    assert_eq!(p.local.progress(&remote).unwrap().tag, "On list · 99%");
    assert_eq!(p.local_status(&item("first")), "Stopped locally");
    p.reply(
        "job.event",
        &json!({"eventType":"updated","job":{"id":"b","state":"failed"}}),
    );
    assert!(p.local.progress(&remote).unwrap().failed);
    p.reply(
        "job.event",
        &json!({"eventType":"removed","job":{"id":"b"}}),
    );
    assert_eq!(p.local.progress(&remote).unwrap().tag, "On list · done");
    p.reply("groups.changed", &json!([]));
    assert!(p.local.progress(&remote).is_none());
    p.reply(
        "settings.changed",
        &json!({"downloadGroups":[{"id":"package","jobIds":["a"]}]}),
    );
    assert_eq!(p.local_status(&item("first")), "Completed");
    p.reply("jobs.snapshot", &json!({"jobs":[]}));
    assert!(p.local.progress(&remote).is_none());
}

#[test]
fn followups_use_account_and_host_folder_contract() {
    let mut p = catalog(&[]);
    assert_eq!(p.action("provider.next").unwrap().0, "remote.account.get");
    p.reply(
        "remote.account.result",
        &json!({"ok":true,"accounts":[{"provider":"torbox","hasKey":true,"plan":"Pro"}]}),
    );
    assert_eq!(
        p.action("provider.next"),
        Some(("folders.space".into(), json!({"paths":["/files"]})))
    );
    p.reply(
        "folders.spaceResult",
        &json!({"ok":true,"folders":[{"path":"/files","freeBytes":123}]}),
    );
    assert_eq!(p.action("provider.next"), None);
    p.reply("settings.changed",&json!({"defaultDownloadDirectory":"/files","favoriteFolders":[{"name":"other","path":"/other"}]}));
    p.action("provider.folder");
    assert!(p.modal());
    assert_eq!(
        p.action("provider.pick:1").unwrap().1,
        json!({"paths":["/other"]})
    );
    assert_eq!(p.destination(), "/other");
}

#[cfg(windows)]
#[test]
fn modal_hits_exclude_background_actions() {
    use mdshared_text::Bitmap;
    use mdshared_ui::gfx::{Gfx, Painter};
    let mut gfx = Gfx::new();
    let mut p = catalog(&[]);
    for dark in [true, false] {
        let mut render = |p: &mut Provider| {
            let mut bitmap = Bitmap::new(1150, 620);
            let mut hits = Vec::new();
            p.draw(
                &mut Painter::new(&mut bitmap, &mut gfx, 1.),
                Rect::new(20., 30., 1110., 570.),
                dark,
                &mut |r, id| {
                    assert!(r.w > 0. && r.h > 0. && id.starts_with("provider."));
                    hits.push(id.to_string());
                },
            );
            hits
        };
        assert!(render(&mut p).iter().any(|s| s == "provider.selected"));
        p.action("provider.delete");
        assert_eq!(render(&mut p), ["provider.confirm", "provider.cancel"]);
        p.action("provider.cancel");
        p.action("provider.hosters");
        p.reply(
            "remote.hostersResult",
            &json!({"ok":true,"hosters":[{"name":"Cloud","available":true}]}),
        );
        let hits = render(&mut p);
        assert!(hits.iter().any(|s| s == "provider.down"));
        assert!(!hits.iter().any(|s| s == "provider.delete"));
        p.action("provider.close");
    }
}

fn item(id: &str) -> Value {
    json!({"provider":"torbox","kind":"torrents","itemId":id,"name":id,"stage":"ready","cached":true,
        "files":[{"fileId":"1","relativePath":"dir/a","selectable":true,"size":12},
                 {"fileId":"2","relativePath":"dir/b","selectable":true,"size":24},
                 {"fileId":"3","relativePath":null,"selectable":false},
                 {"fileId":"4","relativePath":"infected","infected":true,"selectable":false}]})
}
fn catalog(jobs: &[Value]) -> Provider {
    let mut p = Provider::default();
    let (k,v)=p.open("torbox",&json!({"hostKind":"linux","settings":{"defaultDownloadDirectory":"/files","defaultQueueId":4}}),jobs).unwrap();
    assert_eq!(k, "remote.item.get");
    assert_eq!(v["includeFiles"], true);
    p.reply(
        "remote.item.result",
        &json!({"ok":true,"items":[item("first"),item("second")],"hasMore":true}),
    );
    p
}
#[test]
fn tree_and_item_scoped_choices() {
    let mut p = catalog(&[]);
    p.action("provider.tick:2");
    assert_eq!(p.row().unwrap().tree.chosen(), ["2"]);
    p.action("provider.fold:1");
    p.action("provider.row:1");
    assert_eq!(p.row().unwrap().tree.chosen(), ["1", "2"]);
    p.action("provider.none");
    assert!(p.action("provider.selected").is_none());
    p.action("provider.row:0");
    let (k, v) = p.action("provider.selected").unwrap();
    assert_eq!(k, "remote.add");
    assert_eq!(
        v,
        json!({"itemKind":"torrents","itemId":"first","provider":"torbox","fileIds":["2"],"selection":"chosen","destination":"/files","queueId":4,"startMode":"startNow"})
    );
    assert!(p.action("provider.download").is_none());
    p.reply(
        "remote.addResult",
        &json!({"ok":true,"note":"Existing job","job":{"id":"j"}}),
    );
    assert!(p.visible());
}
#[test]
fn existing_job_selection_and_confirmation() {
    let job = json!({"id":"j","provider":"torbox","kind":"torrents","itemId":"first","state":"waiting","destination":"/locked"});
    let mut p = catalog(&[job]);
    assert_eq!(p.destination(), "/locked");
    assert_eq!(
        p.action("provider.selected"),
        Some((
            "remote.select".into(),
            json!({"jobId":"j","all":true,"fileIds":null})
        ))
    );
    p.reply(
        "remote.actionResult",
        &json!({"ok":false,"error":"Try later"}),
    );
    assert_eq!(p.notice, "Try later");
    assert!(p.action("provider.delete").is_none());
    p.action("provider.cancel");
    assert!(p.action("provider.confirm").is_none());
    p.action("provider.delete");
    p.action("provider.row:1");
    assert_eq!(
        p.action("provider.confirm"),
        Some((
            "remote.deleteRemote".into(),
            json!({"jobId":"j","confirmed":true})
        ))
    );
    p.reply("remote.actionResult", &json!({"ok":true}));
    assert_eq!(p.row().unwrap().id(), "second");
    p.action("provider.delete");
    assert_eq!(
        p.action("provider.confirm").unwrap().1,
        json!({"provider":"torbox","kind":"torrents","itemId":"second","confirmed":true})
    );
}
#[test]
fn page_offsets_count_duplicates_and_refresh_keeps_empty_choice() {
    let mut p = catalog(&[]);
    p.action("provider.none");
    assert_eq!(p.action("provider.more").unwrap().1["offset"], 2);
    p.reply(
        "remote.item.get",
        &json!({"ok":true,"items":[item("second"),item("third")],"hasMore":true}),
    );
    assert_eq!(p.current().rows.len(), 3);
    assert_eq!(p.current().offset, 4);
    p.action("provider.refresh");
    p.reply(
        "remote.item.result",
        &json!({"ok":true,"items":[item("third"),item("first")]}),
    );
    assert_eq!(p.row().unwrap().id(), "first");
    assert!(p.action("provider.selected").is_none());
}
#[test]
fn check_ignores_held_and_failed_items_cannot_download() {
    let mut p = catalog(&[json!({"provider":"torbox","state":"intended","heldForApproval":true})]);
    assert!(p.action("provider.check").is_none());
    p.action("provider.tab:1");
    p.reply("remote.item.result",&json!({"ok":true,"items":[{"provider":"torbox","kind":"webdl","stage":"failed","itemId":"first"}]}));
    assert!(p.action("provider.download").is_none());
    p.action("provider.tab:0");
    assert_eq!(p.row().unwrap().tree.chosen().len(), 2);
}

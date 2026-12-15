use super::*;

fn dialog(id: &str, jobs: &[Value], groups: &[Value]) -> JobTools {
    let mut t = JobTools::default();
    assert!(
        t.open(
            id,
            &json!({"capabilities":["folders","jobs","moveSourceGuard"]}),
            &json!({}),
            jobs,
            groups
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
    t.open("detachQueue", &hello, &settings, &jobs, &[]);
    let req = t.action("jt.apply").unwrap().1;
    assert_eq!(
        req,
        json!({"jobId":"a","detach":true,"expectedQueueId":0,"expectedSourceQueueGeneration":settings["queues"][0]["generation"]})
    );
    t.reply("job.actionResult", &json!({"ok":true}));
    t.open("assignQueue", &hello, &settings, &jobs, &[]);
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

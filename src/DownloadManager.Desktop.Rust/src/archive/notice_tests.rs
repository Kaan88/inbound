use super::*;

fn locked(id: &str, package: &str) -> Value {
    json!({"id":id,"jobIds":[id],"packageId":package,"state":"failed","needsPassword":true,
        "name":format!("{id}.zip"),"attempts":1,"failureKind":"passwordRequired"})
}

#[test]
fn global_password_notice_survives_disabled_completions_until_dismissed_per_attempt() {
    let mut a = Archive::default();
    a.configure(true, false);
    let mut set = locked("a", "p");
    a.update(&[set.clone()]);
    assert!(a.has_notice());
    a.action("archive.dismiss:a");
    a.update(&[set.clone()]);
    assert!(!a.has_notice());
    a.action("archive.noticePassword:a");
    assert!(!a.inline() && !a.visible());
    set["attempts"] = json!(2);
    a.update(&[set]);
    assert!(a.has_notice());
    a.update(&[]);
    assert!(!a.has_notice());
}

#[test]
fn notice_uses_only_the_first_locked_sets_known_package_and_rows_stay_individual() {
    let mut a = Archive::default();
    let groups = [json!({"id":"p","name":"Bundle","jobIds":["a","b"]})];
    let mut second = locked("b", "p");
    second["hasPassword"] = json!(true);
    second["failureKind"] = json!("wrongPassword");
    a.update(&[locked("a", "p"), second, locked("c", "q")]);
    a.action_with_groups("archive.inline:a", &groups);
    assert!(a.inline());
    a.field.field_mut().set_text("individual");
    a.action_with_groups("archive.noticePassword:a", &groups);
    assert!(a.visible() && a.field.is_empty());
    let target = a.password_set().unwrap();
    assert_eq!(target["name"], "Bundle");
    assert_eq!(target["hasPassword"], true);
    assert_ne!(target["failureKind"], "wrongPassword");
    a.field.field_mut().set_text("shared");
    assert_eq!(
        a.action_with_groups(SUBMIT, &groups).unwrap(),
        (
            "archive.setPassword".into(),
            json!({"packageId":"p","password":"shared"})
        )
    );
}

#[test]
fn changed_or_missing_group_blocks_both_package_actions_and_discards_input() {
    let group = json!({"id":"p","name":"Bundle","jobIds":["a","b"]});
    for live in [
        vec![],
        vec![json!({"id":"p","name":"Bundle","jobIds":["a","c"]})],
        vec![json!({"id":"p","name":"Bundle","jobIds":["a","b","c"]})],
        vec![group.clone(), group.clone()],
    ] {
        for action in [SUBMIT, FORGET] {
            let mut a = Archive::default();
            a.open_package("p", std::slice::from_ref(&group), true);
            assert!(a.visible());
            a.field.field_mut().set_text("temporary");
            assert!(a.action_with_groups(action, &live).is_none());
            assert!(!a.visible() && a.field.is_empty() && a.has_notice());
            assert!(a.pending.is_none() && a.package_scope.is_none());
        }
    }
}

#[test]
fn notice_rechecks_set_and_volume_membership_even_with_unchanged_group() {
    let groups = [json!({"id":"p","name":"Bundle","jobIds":["a","b","c"]})];
    let mut first = locked("a", "p");
    first["hasPassword"] = json!(true);
    let second = locked("b", "p");
    let mut relinked = second.clone();
    relinked["jobIds"] = json!(["c"]);
    let mut resolved = second.clone();
    resolved["needsPassword"] = json!(false);
    for live in [
        vec![first.clone()],
        vec![first.clone(), locked("b", "q")],
        vec![first.clone(), second.clone(), locked("c", "p")],
        vec![first.clone(), relinked],
        vec![first.clone(), resolved],
    ] {
        for action in [SUBMIT, FORGET] {
            let mut a = Archive::default();
            a.update(&[first.clone(), second.clone()]);
            a.action_with_groups("archive.noticePassword:a", &groups);
            assert!(a.visible());
            a.field.field_mut().set_text("temporary");
            a.update(&live);
            assert!(a.action_with_groups(action, &groups).is_none());
            assert!(!a.visible() && a.field.is_empty() && !a.notice.is_empty());
        }
    }
}

#[test]
fn reordered_snapshots_preserve_the_reviewed_package() {
    let mut a = Archive::default();
    let mut groups = [json!({"id":"p","name":"Bundle","jobIds":["a","b"]})];
    a.update(&[locked("a", "p"), locked("b", "p")]);
    a.action_with_groups("archive.noticePassword:a", &groups);
    a.field.field_mut().set_text("shared");
    groups[0]["jobIds"] = json!(["b", "a"]);
    a.update(&[locked("b", "p"), locked("a", "p")]);
    assert_eq!(
        a.action_with_groups(SUBMIT, &groups).unwrap().1,
        json!({"packageId":"p","password":"shared"})
    );
}

#[test]
fn missing_group_or_no_locked_sibling_keeps_notice_set_scoped() {
    for (sibling, groups) in [
        (locked("b", "p"), vec![]),
        (locked("b", "q"), vec![json!({"id":"p","name":"Bundle"})]),
    ] {
        let mut a = Archive::default();
        a.update(&[locked("a", "p"), sibling]);
        a.action_with_groups("archive.noticePassword:a", &groups);
        assert!(a.inline());
        a.field.field_mut().set_text("single");
        assert_eq!(
            a.action(SUBMIT).unwrap().1,
            json!({"setId":"a","password":"single"})
        );
    }
}

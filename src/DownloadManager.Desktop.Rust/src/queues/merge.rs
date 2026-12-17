//! Reapply a normalized Scheduler draft to a fresh Host snapshot before CAS.
use super::identity;
use serde_json::Value;
use std::collections::HashMap;
use uuid::Uuid;

const INVALID: &str = "Invalid Scheduler settings. Reopen to refresh.";
const UNSUPPORTED: &str = "Unsupported Scheduler change. Reopen to refresh.";
const REPLACED: &str = "Queue removed or replaced. Reopen to refresh.";
const CONFLICT: &str = "Schedule changed elsewhere. Reopen to refresh.";
const ALLOW: &str = "allowSystemCompletionActions";
const LIMITS: &[&str] = &[
    "maxConcurrentDownloads",
    "quotaEnabled",
    "quotaBytes",
    "quotaWindowHours",
];
pub(super) const SCHEDULE: &[&str] = &[
    "id",
    "name",
    "queueId",
    "enabled",
    "kind",
    "startDate",
    "days",
    "startTime",
    "stopTime",
    "startOnHostStartup",
    "timedStartEnabled",
    "repeatEveryMinutes",
    "openFileWhenDone",
    "exitWhenDone",
    "shutdownWhenDone",
    "shutdownMode",
    "forceShutdown",
    "siteTransfers",
];
const RUNTIME: &[&str] = &["lastRunAt", "lastRunError", "lastStartDate", "lastStopDate"];

struct Snapshot<'a> {
    queues: HashMap<i64, &'a Value>,
    schedules: HashMap<Uuid, &'a Value>,
    order: Vec<Uuid>,
}

impl<'a> Snapshot<'a> {
    fn read(settings: &'a Value) -> Result<Self, String> {
        let mut queues = HashMap::new();
        for q in settings["queues"].as_array().ok_or(INVALID)? {
            let id = identity(q).ok_or(INVALID)?;
            if queues.insert(id, q).is_some() || q["resetQuota"] == true {
                return Err(INVALID.into());
            }
        }
        let mut schedules = HashMap::new();
        let mut order = Vec::new();
        for s in settings["schedules"].as_array().ok_or(INVALID)? {
            let id = Uuid::parse_str(s["id"].as_str().ok_or(INVALID)?).map_err(|_| INVALID)?;
            let queue = s["queueId"].as_i64().ok_or(INVALID)?;
            if id.is_nil() || !queues.contains_key(&queue) || schedules.insert(id, s).is_some() {
                return Err(INVALID.into());
            }
            order.push(id);
        }
        Ok(Self {
            queues,
            schedules,
            order,
        })
    }

    fn check_queue(&self, live: &Self, id: &Value) -> Result<(), String> {
        let id = id.as_i64().ok_or(INVALID)?;
        if self.queues.get(&id).ok_or(INVALID)?["generation"]
            != live.queues.get(&id).ok_or(REPLACED)?["generation"]
        {
            return Err(REPLACED.into());
        }
        Ok(())
    }
}

// Drafts originate as a clone. Clearing an optional value writes null; losing
// a key entirely is never an editor operation.
fn check_changes(base: &Value, draft: &Value, allowed: &[&str]) -> Result<(), String> {
    let old = base.as_object().ok_or(INVALID)?;
    let new = draft.as_object().ok_or(INVALID)?;
    if old.keys().any(|k| !new.contains_key(k))
        || new
            .iter()
            .any(|(k, v)| old.get(k) != Some(v) && !allowed.contains(&k.as_str()))
    {
        return Err(UNSUPPORTED.into());
    }
    Ok(())
}

fn same_config(base: &Value, fresh: &Value) -> bool {
    // Null properties are omitted by IPC, so even a removed runtime key
    // (e.g. a cleared lastRunError) is an ordinary refresh.
    base.as_object()
        .into_iter()
        .chain(fresh.as_object())
        .flat_map(|obj| obj.keys())
        .all(|k| RUNTIME.contains(&k.as_str()) || base.get(k) == fresh.get(k))
}

fn present<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    v.get(k).filter(|v| !v.is_null())
}

fn changed(a: &Value, b: &Value, fields: &[&str]) -> bool {
    fields.iter().any(|&k| present(a, k) != present(b, k))
}

pub(super) fn merge(base: &Value, draft: &Value, fresh: &Value) -> Result<Value, String> {
    check_changes(base, draft, &["queues", "schedules", ALLOW])?;
    if fresh["revision"].as_u64().ok_or(INVALID)? < base["revision"].as_u64().ok_or(INVALID)? {
        return Err(INVALID.into());
    }
    let old = Snapshot::read(base)?;
    let edit = Snapshot::read(draft)?;
    let live = Snapshot::read(fresh)?;
    let mut result = fresh.clone();
    if draft.get(ALLOW) != base.get(ALLOW) {
        if !draft[ALLOW].is_boolean() || fresh.get(ALLOW) != base.get(ALLOW) {
            return Err("Computer action permission changed elsewhere. Reopen to refresh.".into());
        }
        result[ALLOW] = draft[ALLOW].clone();
    }

    // Queue CRUD and ordering have separate commands. The Host may return
    // queues in another order than the sorted editor baseline.
    let rows = base["queues"].as_array().ok_or(INVALID)?;
    let edits = draft["queues"].as_array().ok_or(INVALID)?;
    if rows.len() != edits.len() {
        return Err(UNSUPPORTED.into());
    }
    for (before, after) in rows.iter().zip(edits) {
        if before == after {
            continue;
        }
        check_changes(before, after, &[LIMITS, &["retryLimit"]].concat())?;
        old.check_queue(&live, &before["id"])?;
        let current = result["queues"]
            .as_array_mut()
            .ok_or(INVALID)?
            .iter_mut()
            .find(|q| q["id"] == before["id"])
            .ok_or(REPLACED)?;
        for group in [LIMITS, &["retryLimit"][..]] {
            if changed(before, after, group) {
                if changed(before, current, group) {
                    return Err("Queue policy changed elsewhere. Reopen to refresh.".into());
                }
                for &k in group {
                    if before.get(k) != after.get(k) {
                        current[k] = after[k].clone();
                    }
                }
            }
        }
    }

    // The editor can remove existing schedules and append new ones, never
    // reorder. Keep the live order and any schedules added by another client.
    let retained = old
        .order
        .iter()
        .filter(|id| edit.schedules.contains_key(id));
    let added = edit
        .order
        .iter()
        .filter(|id| !old.schedules.contains_key(id));
    if !retained.chain(added).eq(edit.order.iter()) {
        return Err(UNSUPPORTED.into());
    }
    let schedules = result["schedules"].as_array_mut().ok_or(INVALID)?;
    for id in &old.order {
        let before = old.schedules[id];
        let after = edit.schedules.get(id).copied();
        if after == Some(before) {
            continue;
        }
        old.check_queue(&live, &before["queueId"])?;
        let current = live.schedules.get(id).ok_or(CONFLICT)?;
        // Compare the entire configuration, including unknown future fields.
        // Run history can advance independently while the editor is open.
        if !same_config(before, current) {
            return Err(CONFLICT.into());
        }
        let index = schedules
            .iter()
            .position(|s| s["id"] == before["id"])
            .ok_or(CONFLICT)?;
        if let Some(after) = after {
            check_changes(before, after, SCHEDULE)?;
            if before["id"] != after["id"] {
                return Err(UNSUPPORTED.into());
            }
            edit.check_queue(&live, &after["queueId"])?;
            check_permission(base, fresh, after)?;
            for &k in SCHEDULE {
                if before.get(k) != after.get(k) {
                    schedules[index][k] = after[k].clone();
                }
            }
        } else {
            schedules.remove(index);
        }
    }
    for id in edit
        .order
        .iter()
        .filter(|id| !old.schedules.contains_key(id))
    {
        if live.schedules.contains_key(id) {
            return Err(CONFLICT.into());
        }
        let new = edit.schedules[id];
        check_changes(&serde_json::json!({}), new, SCHEDULE)?;
        edit.check_queue(&live, &new["queueId"])?;
        check_permission(base, fresh, new)?;
        schedules.push(new.clone());
    }
    Ok(result)
}

fn check_permission(base: &Value, fresh: &Value, schedule: &Value) -> Result<(), String> {
    if base.get(ALLOW) != fresh.get(ALLOW)
        && (schedule["exitWhenDone"] == true || schedule["shutdownWhenDone"] == true)
    {
        return Err("Computer action permission changed elsewhere. Reopen to refresh.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings() -> Value {
        json!({"revision":1, "queues":[
            {"id":7,"generation":Uuid::new_v4().to_string(),"maxConcurrentDownloads":1,
             "quotaEnabled":true,"quotaBytes":50,"quotaWindowHours":2,"quotaBytesUsed":4},
            {"id":9,"generation":Uuid::new_v4().to_string()}
        ],"schedules":[{"id":Uuid::new_v4().to_string(),"queueId":7,"name":"Daily",
            "startTime":"09:00","lastRunError":"Offline"}]})
    }

    #[test]
    fn applies_only_local_policy_and_config_to_live_rows() {
        let base = settings();
        let mut draft = base.clone();
        draft["queues"][0]["quotaBytes"] = json!(100);
        draft["schedules"][0]["queueId"] = json!(9);
        let mut fresh = base.clone();
        fresh["revision"] = json!(3);
        fresh["other"] = json!({"future":true});
        fresh["queues"].as_array_mut().unwrap().reverse();
        let q = &mut fresh["queues"][1];
        q["quotaBytesUsed"] = json!(17);
        q["quotaWindowStart"] = json!("2026-12-15T09:00:00Z");
        q["jobOrder"] = json!([Uuid::new_v4().to_string()]);
        q["isRunning"] = json!(true);
        q["retryLimit"] = json!(2);
        fresh["schedules"][0]
            .as_object_mut()
            .unwrap()
            .remove("lastRunError");
        fresh["schedules"][0]["lastRunAt"] = json!("2026-12-15T09:00:00Z");
        let mut expected = fresh.clone();
        expected["queues"][1]["quotaBytes"] = json!(100);
        expected["schedules"][0]["queueId"] = json!(9);
        assert_eq!(merge(&base, &draft, &fresh).unwrap(), expected);
    }

    #[test]
    fn rejects_conflicts_and_reused_source_or_destination() {
        let base = settings();
        let mut draft = base.clone();
        draft["queues"][0]["quotaBytes"] = json!(100);
        draft["schedules"][0]["queueId"] = json!(9);
        for path in [
            "/queues/0/quotaWindowHours",
            "/schedules/0/name",
            "/queues/0/generation",
            "/queues/1/generation",
        ] {
            let mut fresh = base.clone();
            *fresh.pointer_mut(path).unwrap() = if path.ends_with("Hours") {
                json!(4)
            } else {
                json!(Uuid::new_v4().to_string())
            };
            assert!(merge(&base, &draft, &fresh).is_err(), "{path}");
        }
    }

    #[test]
    fn reconciles_add_delete_and_global_permission_without_replacing_live_list() {
        let base = settings();
        let mut draft = base.clone();
        draft[ALLOW] = json!(true);
        let added =
            json!({"id":Uuid::new_v4().to_string(),"queueId":9,"name":"New","startTime":"11:00"});
        draft["schedules"] = json!([added]);
        let mut fresh = base.clone();
        let other = settings()["schedules"][0].clone();
        fresh["schedules"]
            .as_array_mut()
            .unwrap()
            .push(other.clone());
        let result = merge(&base, &draft, &fresh).unwrap();
        assert_eq!(result["schedules"], json!([other, added]));
        assert_eq!(result[ALLOW], true);
        fresh["schedules"][1] = added;
        assert!(merge(&base, &draft, &fresh).is_err());
        fresh["schedules"].as_array_mut().unwrap().pop();
        fresh["schedules"][0]["enabled"] = json!(false);
        assert!(merge(&base, &draft, &fresh).is_err());
    }

    #[test]
    fn rejects_unsupported_deltas_and_ambiguous_identity() {
        let base = settings();
        for path in [
            "/other",
            "/queues/0/resetQuota",
            "/queues/0/quotaBytesUsed",
            "/queues/0/isRunning",
            "/schedules/0/lastRunAt",
        ] {
            let mut draft = base.clone();
            let (parent, key) = path.rsplit_once('/').unwrap();
            draft.pointer_mut(parent).unwrap()[key] = json!(true);
            assert!(merge(&base, &draft, &base).is_err(), "{path}");
        }
        for key in ["queues", "schedules"] {
            let mut fresh = base.clone();
            fresh[key]
                .as_array_mut()
                .unwrap()
                .push(base[key][0].clone());
            assert!(merge(&base, &base, &fresh).is_err());
        }
    }
}

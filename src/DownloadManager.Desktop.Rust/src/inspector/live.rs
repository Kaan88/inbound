use super::{Inspector, Value, list, num, string};
use serde_json::json;
use std::cmp::Ordering;
use std::collections::HashMap;

#[derive(Default)]
pub struct Live {
    job: String,
    draft: HashMap<u64, &'static str>,
    numbers: HashMap<(String, u64), usize>,
    pub(super) file_order: Order,
    pub(super) peer_order: Order,
    pub(super) tracker_order: Order,
}

// TorrentControlRules.CanRecheck / CanAnnounce. Checking is a separate
// flag from the job's verifying state, and paused jobs can have disk data.
pub(crate) fn control_reason(
    job: &Value,
    command: &str,
    controls: Option<bool>,
) -> Option<&'static str> {
    match controls {
        None => return Some("Torrent controls haven't been confirmed by the Host."),
        Some(false) => {
            return Some("This server doesn't have that yet. Update Inbound there to use it.");
        }
        Some(true) => {}
    }
    let t = &job["torrent"];
    let state = string(&job["state"]);
    if !t.is_object() {
        return Some("Select a torrent.");
    }
    match command {
        "announce" => {
            let active = matches!(state, "connecting" | "downloading" | "verifying")
                || (state == "completed" && (t["seeding"] == true || t["repairing"] == true));
            (!active).then_some("The torrent isn't running, so it can't ask for peers now.")
        }
        "recheck" if state == "cancelled" => Some("A cancelled torrent can't be checked."),
        "recheck" if t["hasMetadata"] != true => {
            Some("The file list is not in yet, so there is nothing to check.")
        }
        "recheck" if t["checking"] == true => Some("The torrent is already being checked."),
        "recheck" if state == "completed" => {
            (t["repairing"] == true).then_some("The torrent is being repaired.")
        }
        "recheck" => (num(&job["receivedBytes"]) <= 0.)
            .then_some("Nothing of this torrent is on disk, so there is nothing to check."),
        _ => Some("Unknown torrent control."),
    }
}

pub(super) fn choosing(j: &Value) -> bool {
    j["torrent"]["awaitingFileChoice"] == true
        && !matches!(string(&j["state"]), "completed" | "cancelled")
}

pub(super) fn torrent_action(
    j: &Value,
    can_seed: bool,
) -> Option<(&'static str, &'static str, u8)> {
    let t = &j["torrent"];
    if j["state"] == "completed" {
        if t["repairing"] == true {
            return Some(("Stop repair", "inspector.stopSeeding", 0));
        }
        if t["seeding"] == true {
            return Some(("Stop seeding", "inspector.stopSeeding", 0));
        }
        return (can_seed && t["seedGoal"] != "never" && j["fileRemovedAfterExtraction"] != true)
            .then_some(("Start seeding", "inspector.startSeeding", 0));
    }
    Some(if choosing(j) {
        ("Choose files", "inspector.tab:1", 1)
    } else if j["canResume"] == true {
        ("Resume", "inspector.resume", 0)
    } else {
        (
            "Stop",
            if j["canPause"] == true {
                "inspector.stop"
            } else {
                ""
            },
            0,
        )
    })
}

pub(super) fn added(j: &Value, details: &Value) -> Option<String> {
    let stamp = j["createdAt"]
        .as_str()
        .or_else(|| details["addedAt"].as_str())?;
    // Like the list, retain the Host's transmitted wall time.
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .get(stamp.get(5..7)?.parse::<usize>().ok()?.checked_sub(1)?)?;
    let day = stamp.get(8..10)?.parse::<u8>().ok()?;
    let source = j["torrent"]["source"]
        .as_str()
        .or_else(|| details["source"].as_str());
    let from = match source {
        Some("file") => " · from a .torrent file",
        Some("magnet") => " · from a magnet link",
        _ => "",
    };
    Some(format!(
        "{day} {month} {} {}{from}",
        stamp.get(..4)?,
        stamp.get(11..16)?
    ))
}

pub(crate) fn priority(f: &Value) -> &'static str {
    match (f["wanted"] == true, string(&f["priority"])) {
        (false, _) => "skip",
        (_, "low") => "low",
        (_, "high") => "high",
        _ => "normal",
    }
}

impl Inspector {
    // Even a sparse priority write releases a waiting magnet. Stage every
    // edit by file index until the explicit Start, including across refreshes.
    pub(super) fn choose(&mut self, command: &str) -> bool {
        if self.tab != 1 || self.live.job.is_empty() {
            return false;
        }
        let (action, target) = match command.split_once(':') {
            Some((kind @ ("priority" | "wanted"), index)) => {
                let Ok(index) = index.parse::<u64>() else {
                    return false;
                };
                (kind, Some(index))
            }
            None if matches!(command, "selectAll" | "selectNone") => (command, None),
            _ => return false,
        };
        let mut edits = Vec::new();
        let filter = self.filter.to_lowercase();
        for f in self.rows("files") {
            let Some(index) = f["index"].as_u64() else {
                continue;
            };
            if target.is_some_and(|id| id != index)
                || (!filter.is_empty() && !string(&f["path"]).to_lowercase().contains(&filter))
            {
                continue;
            }
            let old = self.live.choice(f);
            let new = match action {
                "selectAll" if old == "skip" => "normal",
                "selectNone" => "skip",
                "wanted" => {
                    if old == "skip" {
                        "normal"
                    } else {
                        "skip"
                    }
                }
                "priority" => match old {
                    "normal" => "high",
                    "high" => "low",
                    _ => "normal",
                },
                _ => continue,
            };
            edits.push((index, new));
        }
        self.live.draft.extend(edits);
        true
    }

    /// Send this as torrent.setFiles only on inspector.startFiles.
    pub fn start_files(&self, job: &Value) -> Option<Value> {
        let id = job["id"].as_str()?;
        if id.is_empty() || id != self.live.job || !choosing(job) || job["state"] == "verifying" {
            return None;
        }
        let mut indexes = Vec::new();
        let mut priorities = Vec::new();
        for f in self.rows("files") {
            let index = f["index"].as_u64()?;
            let choice = self.live.choice(f);
            if choice != "skip" {
                indexes.push(index);
                priorities.push(json!({"index":index,"priority":choice}));
            }
        }
        (!indexes.is_empty())
            .then(|| json!({"jobId":id,"fileIndexes":indexes,"priorities":priorities}))
    }
}

pub(super) fn flags(peer: &Value) -> &'static str {
    let f = list(&peer["flags"]);
    match (f.iter().any(|v| v == "utp"), f.iter().any(|v| v == "seed")) {
        (true, true) => "uTP seed",
        (true, false) => "uTP",
        (false, true) => "TCP seed",
        _ => "TCP",
    }
}

#[derive(Default)]
pub(super) struct Order {
    key: String,
    ascending: bool,
    shown: HashMap<(String, u64, usize), usize>,
}

impl Order {
    pub(super) fn direction(&self, key: &str) -> Option<bool> {
        (key == self.key).then_some(self.ascending)
    }

    fn click(&mut self, key: &str) {
        let first = !matches!(
            key,
            "Has" | "Down" | "Seeds" | "Size" | "Progress" | "Priority" | "Done"
        );
        match self.direction(key) {
            None => {
                self.key = key.into();
                self.ascending = first;
            }
            Some(dir) if dir == first => self.ascending = !dir,
            _ => self.key.clear(),
        }
        self.shown.clear();
    }

    fn compare(&self, order: Ordering) -> Ordering {
        if self.ascending {
            order
        } else {
            order.reverse()
        }
    }

    // Keep surviving identities in place, append new arrivals in sorted
    // order, and always read values from the fresh Host snapshot.
    fn hold(&mut self, indices: &mut [usize], keys: &[(String, u64, usize)], held: bool) {
        if held && !self.shown.is_empty() {
            indices.sort_by_key(|&i| self.shown.get(&keys[i]).copied().unwrap_or(usize::MAX));
        }
        self.shown.clear();
        self.shown.extend(
            indices
                .iter()
                .enumerate()
                .map(|(pos, &i)| (keys[i].clone(), pos)),
        );
    }
}

impl Live {
    pub(super) fn bind(&mut self, job: &Value) {
        let id = string(&job["id"]);
        if self.job != id {
            *self = Self {
                job: id.into(),
                ..Default::default()
            };
        }
        if !choosing(job) {
            self.draft.clear();
        }
    }

    pub(super) fn choice(&self, file: &Value) -> &'static str {
        file["index"]
            .as_u64()
            .and_then(|i| self.draft.get(&i).copied())
            .unwrap_or_else(|| priority(file))
    }

    pub(super) fn sort(&mut self, tab: usize, key: &str) -> bool {
        match (tab, key) {
            (1, "Name" | "Size" | "Progress" | "Priority" | "Done") => self.file_order.click(key),
            (2, "Peer" | "Client" | "Flags" | "Has" | "Down") => self.peer_order.click(key),
            (3, "Tracker" | "Status" | "Seeds") => self.tracker_order.click(key),
            _ => return false,
        }
        true
    }

    pub(super) fn progress(&self, file: &Value) -> Option<f64> {
        if self.choice(file) == "skip" {
            return None;
        }
        let done = file["done"].as_f64()?;
        let size = file["size"].as_f64()?;
        Some(if size <= 0. {
            1.
        } else {
            (done / size).clamp(0., 1.)
        })
    }

    // Return positions in the filtered slice only. Host indices stay on the
    // original rows and are the identities for both pointer hold and edits.
    pub(super) fn files(&mut self, rows: &[&Value], held: bool) -> Vec<usize> {
        let mut indices: Vec<_> = (0..rows.len()).collect();
        let sort = &self.file_order;
        if sort.key.is_empty() {
            return indices;
        }
        let rank = |f| match self.choice(f) {
            "high" => 3,
            "normal" => 2,
            "low" => 1,
            _ => 0,
        };
        let paths: Vec<_> = if sort.key == "Name" {
            rows.iter()
                .map(|f| string(&f["path"]).to_lowercase())
                .collect()
        } else {
            Vec::new()
        };
        indices.sort_by(|&i, &k| {
            let (a, b) = (rows[i], rows[k]);
            let order = match sort.key.as_str() {
                "Name" => crate::list::natural(&paths[i], &paths[k]),
                "Size" => a["size"].as_u64().cmp(&b["size"].as_u64()),
                "Priority" => rank(a).cmp(&rank(b)),
                "Progress" => {
                    let (x, y) = (self.progress(a), self.progress(b));
                    if x.is_none() != y.is_none() {
                        return x.is_none().cmp(&y.is_none());
                    }
                    x.partial_cmp(&y).unwrap_or(Ordering::Equal)
                }
                "Done" => {
                    let (x, y) = (a["done"].as_u64(), b["done"].as_u64());
                    if x.is_none() != y.is_none() {
                        return x.is_none().cmp(&y.is_none());
                    }
                    x.cmp(&y)
                }
                _ => Ordering::Equal,
            };
            sort.compare(order)
        });
        if matches!(sort.key.as_str(), "Progress" | "Priority" | "Done") {
            let keys: Vec<_> = rows
                .iter()
                .map(|f| (String::new(), f["index"].as_u64().unwrap_or_default(), 0))
                .collect();
            self.file_order.hold(&mut indices, &keys, held);
        }
        indices
    }

    pub(super) fn peers(&mut self, rows: &[Value], held: bool) -> Vec<(usize, usize)> {
        if self.numbers.len() > 5000 {
            self.numbers.clear();
            self.peer_order.shown.clear();
        }
        let keys: Vec<_> = rows
            .iter()
            .map(|p| {
                let key = (
                    string(&p["address"]).to_owned(),
                    p["port"].as_u64().unwrap_or_default(),
                );
                let next = self.numbers.len() + 1;
                let number = *self.numbers.entry(key).or_insert(next);
                (String::new(), 0, number)
            })
            .collect();
        let mut indices: Vec<_> = (0..rows.len()).collect();
        let sort = &mut self.peer_order;
        let busy = |p: &Value| num(&p["downloadRate"]) + num(&p["uploadRate"]);
        indices.sort_by(|&i, &k| {
            let (a, b) = (&rows[i], &rows[k]);
            let number = keys[i].2.cmp(&keys[k].2);
            let cmp = match sort.key.as_str() {
                "Peer" => number,
                "Client" => {
                    let (x, y) = (string(&a["client"]).trim(), string(&b["client"]).trim());
                    if x.is_empty() != y.is_empty() {
                        return x.is_empty().cmp(&y.is_empty());
                    }
                    x.to_lowercase().cmp(&y.to_lowercase())
                }
                "Flags" => flags(a).cmp(flags(b)),
                "Has" | "Down" => {
                    let field = if sort.key == "Has" {
                        "progress"
                    } else {
                        "downloadRate"
                    };
                    match (a[field].as_f64(), b[field].as_f64()) {
                        (Some(x), Some(y)) => x.total_cmp(&y),
                        (None, Some(_)) => return Ordering::Greater,
                        (Some(_), None) => return Ordering::Less,
                        (None, None) => Ordering::Equal,
                    }
                }
                _ => Ordering::Equal,
            };
            sort.compare(cmp)
                .then_with(|| busy(b).total_cmp(&busy(a)))
                .then(number)
        });
        sort.hold(&mut indices, &keys, held);
        indices.into_iter().map(|i| (i, keys[i].2)).collect()
    }

    pub(super) fn trackers(&mut self, rows: &[Value], held: bool) -> Vec<usize> {
        // A URL can occur in several tiers. Host refreshes may reorder them.
        let mut seen = HashMap::new();
        let keys: Vec<_> = rows
            .iter()
            .map(|t| {
                let url = string(&t["url"]);
                let tier = t["tier"].as_u64().unwrap_or_default();
                let n = seen.entry((url, tier)).or_insert(0);
                *n += 1;
                (url.to_owned(), tier, *n)
            })
            .collect();
        let mut indices: Vec<_> = (0..rows.len()).collect();
        let sort = &mut self.tracker_order;
        indices.sort_by(|&i, &k| {
            let (a, b) = (&rows[i], &rows[k]);
            let cmp = match sort.key.as_str() {
                "Tracker" => {
                    let name = |i: usize| {
                        let url = &keys[i].0;
                        let host = url
                            .split_once("://")
                            .map_or(url.as_str(), |(_, s)| s)
                            .split(['/', ':'])
                            .next()
                            .unwrap_or_default();
                        (host.to_lowercase(), url.to_lowercase())
                    };
                    name(i).cmp(&name(k))
                }
                "Status" => string(&a["status"]).cmp(string(&b["status"])),
                "Seeds" => {
                    let (x, y) = (a["seeds"].as_u64(), b["seeds"].as_u64());
                    if x.is_none() != y.is_none() {
                        return x.is_none().cmp(&y.is_none());
                    }
                    x.cmp(&y)
                }
                _ => Ordering::Equal,
            };
            sort.compare(cmp)
                .then_with(|| num(&a["tier"]).total_cmp(&num(&b["tier"])))
        });
        sort.hold(&mut indices, &keys, held);
        indices
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_follow_job_state_and_host_probe() {
        let mut j = json!({"state":"paused","receivedBytes":1,"torrent":{"hasMetadata":true}});
        let allowed = |j: &Value, command| control_reason(j, command, Some(true)).is_none();
        assert!(control_reason(&j, "recheck", None).is_some());
        assert!(
            control_reason(&j, "recheck", Some(false))
                .unwrap()
                .contains("Update")
        );
        assert!(allowed(&j, "recheck"));
        assert!(!allowed(&j, "announce"));
        j["torrent"]["hasMetadata"] = json!(false);
        assert!(!allowed(&j, "recheck"));
        j["torrent"]["hasMetadata"] = json!(true);
        j["state"] = json!("cancelled");
        assert!(!allowed(&j, "recheck"));
        j["receivedBytes"] = json!(0);
        for state in ["connecting", "downloading", "verifying"] {
            j["state"] = json!(state);
            assert!(allowed(&j, "announce"));
            assert!(!allowed(&j, "recheck"));
        }
        j["state"] = json!("completed");
        assert!(allowed(&j, "recheck"));
        assert!(!allowed(&j, "announce"));
        j["torrent"]["seeding"] = json!(true);
        assert!(allowed(&j, "announce"));
        assert!(allowed(&j, "recheck"));
        j["torrent"]["checking"] = json!(true);
        assert!(!allowed(&j, "recheck"));
        j["torrent"] = json!({"hasMetadata":true,"repairing":true});
        assert!(!allowed(&j, "recheck"));
        assert!(allowed(&j, "announce"));
        j["state"] = json!("paused");
        assert!(!allowed(&j, "announce"));
    }

    #[test]
    fn file_order_uses_visible_choices_keeps_unknowns_last_and_holds_by_host_index() {
        let a = json!({"index":81,"path":"A10","size":100,"done":30,"wanted":true});
        let b = json!({"index":9,"path":"a2","size":20,"done":15,"wanted":true,"priority":"low"});
        let c = json!({"index":2,"path":"c","size":60,"done":40,"wanted":false});
        let d = json!({"index":55,"path":"d","size":0,"wanted":true,"priority":"high"});
        let rows = [&a, &b, &c, &d];
        let mut live = Live::default();
        for (key, expected) in [
            ("Name", [1, 0, 2, 3]),
            ("Size", [0, 2, 1, 3]),
            ("Progress", [1, 0, 2, 3]),
            ("Progress", [0, 1, 2, 3]),
            ("Done", [2, 0, 1, 3]),
            ("Done", [1, 0, 2, 3]),
            ("Done", [0, 1, 2, 3]),
            ("Priority", [3, 0, 1, 2]),
        ] {
            assert!(live.sort(1, key));
            assert_eq!(live.files(&rows, true), expected, "{key}");
        }
        live.draft.insert(81, "skip");
        let refreshed = [&b, &a, &d];
        assert_eq!(live.files(&refreshed, true), [2, 1, 0]);
        assert_eq!(live.files(&refreshed, false), [2, 0, 1]);
        assert_eq!(live.progress(&a), None);
        assert_eq!(
            live.progress(&json!({"wanted":true,"size":0,"done":0})),
            Some(1.)
        );
    }

    #[test]
    fn waiting_edits_survive_refresh_and_start_includes_hidden_choices() {
        let mut ui = Inspector {
            tab: 1,
            files: json!({"files":[
                {"index":8,"path":"a.txt","wanted":true,"priority":"high"},
                {"index":2,"path":"b.mp4","wanted":true}
            ]}),
            filter: "MP4".into(),
            ..Default::default()
        };
        let mut job = json!({"id":"j","state":"paused","canResume":true,"torrent":{"awaitingFileChoice":true}});
        ui.live.bind(&job);
        assert_eq!(torrent_action(&job, true).unwrap().1, "inspector.tab:1");
        assert!(ui.activate("inspector.choice:selectNone"));
        assert_eq!(ui.files["files"][1]["wanted"], true);
        ui.live.bind(&job);
        assert_eq!(
            ui.start_files(&job).unwrap(),
            json!({"jobId":"j","fileIndexes":[8],
            "priorities":[{"index":8,"priority":"high"}]})
        );
        ui.filter.clear();
        ui.activate("inspector.choice:selectNone");
        assert!(ui.start_files(&job).is_none());
        ui.activate("inspector.choice:wanted:2");
        ui.activate("inspector.choice:priority:2");
        assert_eq!(
            ui.start_files(&job).unwrap()["priorities"],
            json!([{"index":2,"priority":"high"}])
        );
        job["state"] = json!("cancelled");
        assert!(ui.start_files(&job).is_none());
        job["state"] = json!("paused");
        job["id"] = json!("other");
        assert!(ui.start_files(&job).is_none());
    }

    #[test]
    fn completed_torrents_can_start_only_when_enabled_and_repair_can_stop() {
        let mut job = json!({"state":"completed","createdAt":"2026-01-03T15:09:20Z","torrent":{"source":"file"}});
        assert_eq!(
            added(&job, &Value::Null).unwrap(),
            "3 Jan 2026 15:09 · from a .torrent file"
        );
        assert!(torrent_action(&job, false).is_none());
        assert_eq!(
            torrent_action(&job, true).unwrap().1,
            "inspector.startSeeding"
        );
        job["torrent"]["seedGoal"] = json!("never");
        assert!(torrent_action(&job, true).is_none());
        job["torrent"]["seedGoal"] = json!("global");
        job["fileRemovedAfterExtraction"] = json!(true);
        assert!(torrent_action(&job, true).is_none());
        job["fileRemovedAfterExtraction"] = json!(false);
        job["torrent"]["repairing"] = json!(true);
        assert_eq!(torrent_action(&job, false).unwrap().0, "Stop repair");
        assert_eq!(
            torrent_action(&job, false).unwrap().1,
            "inspector.stopSeeding"
        );
    }

    #[test]
    fn pointer_holds_peer_identity_not_stale_values_and_header_click_overrides() {
        let mut live = Live::default();
        let peer = |port, down, up| json!({"address":"::1","port":port,"downloadRate":down,"uploadRate":up});
        let initial = [peer(1, 5, 0), peer(2, 1, 8)];
        assert_eq!(live.peers(&initial, false), [(1, 2), (0, 1)]);
        let next = [peer(2, 0, 0), peer(3, 30, 0), peer(1, 9, 0)];
        assert_eq!(live.peers(&next, true), [(0, 2), (2, 1), (1, 3)]);
        assert_eq!(live.peers(&next, false), [(1, 3), (2, 1), (0, 2)]);
        live.sort(2, "Peer");
        assert_eq!(live.peers(&next, true), [(2, 1), (0, 2), (1, 3)]);
        assert_eq!(live.peers(&next[..2], true), [(0, 2), (1, 3)]);
    }

    #[test]
    fn missing_peer_readings_follow_measured_zero_in_both_directions() {
        let mut live = Live::default();
        let rows = [
            json!({"port":1,"uploadRate":90}),
            json!({"port":2,"downloadRate":0,"progress":0}),
            json!({"port":3,"downloadRate":10,"progress":0.5}),
        ];
        for key in ["Has", "Down"] {
            live.sort(2, key);
            assert_eq!(live.peers(&rows, false), [(2, 3), (1, 2), (0, 1)]);
            live.sort(2, key);
            assert_eq!(live.peers(&rows, false), [(1, 2), (2, 3), (0, 1)]);
        }
    }

    #[test]
    fn duplicate_trackers_hold_separately_and_unknown_counts_stay_last() {
        let mut live = Live::default();
        let mut rows = [
            json!({"url":"a","tier":2,"seeds":10}),
            json!({"url":"a","tier":1,"seeds":2}),
            json!({"url":"b","tier":0,"seeds":-1}),
        ];
        live.sort(3, "Seeds");
        assert_eq!(live.trackers(&rows, false), [0, 1, 2]);
        rows[1]["seeds"] = json!(20);
        assert_eq!(live.trackers(&rows, true), [0, 1, 2]);
        assert_eq!(live.trackers(&rows, false), [1, 0, 2]);
        live.sort(3, "Seeds");
        assert_eq!(live.trackers(&rows, true), [0, 1, 2]);
        live.sort(3, "Seeds");
        assert_eq!(live.trackers(&rows, true), [2, 1, 0]);
    }
}

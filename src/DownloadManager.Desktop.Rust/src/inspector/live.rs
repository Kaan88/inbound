use super::{Inspector, Value, list, num, string};
use serde_json::json;
use std::cmp::Ordering;
use std::collections::HashMap;

#[derive(Default)]
pub struct Live {
    job: String,
    draft: HashMap<u64, &'static str>,
    numbers: HashMap<(String, u64), usize>,
    pub(super) peer_order: Order,
    pub(super) tracker_order: Order,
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

pub(super) fn priority(f: &Value) -> &'static str {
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
    shown: HashMap<(String, usize), usize>,
}

impl Order {
    pub(super) fn direction(&self, key: &str) -> Option<bool> {
        (key == self.key).then_some(self.ascending)
    }

    fn click(&mut self, key: &str) {
        let first = !matches!(key, "Has" | "Down" | "Seeds");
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
    fn hold(&mut self, indices: &mut [usize], keys: &[(String, usize)], held: bool) {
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
            (2, "Peer" | "Client" | "Flags" | "Has" | "Down") => self.peer_order.click(key),
            (3, "Tracker" | "Status" | "Seeds") => self.tracker_order.click(key),
            _ => return false,
        }
        true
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
                (String::new(), number)
            })
            .collect();
        let mut indices: Vec<_> = (0..rows.len()).collect();
        let sort = &mut self.peer_order;
        let busy = |p: &Value| num(&p["downloadRate"]) + num(&p["uploadRate"]);
        indices.sort_by(|&i, &k| {
            let (a, b) = (&rows[i], &rows[k]);
            let number = keys[i].1.cmp(&keys[k].1);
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
                "Has" => num(&a["progress"]).total_cmp(&num(&b["progress"])),
                "Down" => num(&a["downloadRate"]).total_cmp(&num(&b["downloadRate"])),
                _ => Ordering::Equal,
            };
            sort.compare(cmp)
                .then_with(|| busy(b).total_cmp(&busy(a)))
                .then(number)
        });
        sort.hold(&mut indices, &keys, held);
        indices.into_iter().map(|i| (i, keys[i].1)).collect()
    }

    pub(super) fn trackers(&mut self, rows: &[Value], held: bool) -> Vec<usize> {
        let mut seen = HashMap::<&str, usize>::new();
        let keys: Vec<_> = rows
            .iter()
            .map(|t| {
                let url = string(&t["url"]);
                let n = seen.entry(url).or_default();
                *n += 1;
                (url.to_owned(), *n)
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

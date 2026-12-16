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
            if t["repairing"] == true {
                Some("The torrent is being repaired.")
            } else if job["fileRemovedAfterExtraction"] == true && t["seeding"] != true {
                Some("The file was removed after extraction.")
            } else {
                None
            }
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
    let state = string(&j["state"]);
    if state == "completed" {
        if t["repairing"] == true {
            return Some(("Stop repair", "inspector.stopSeeding", 0));
        }
        if t["seeding"] == true {
            return Some(("Stop seeding", "inspector.stopSeeding", 0));
        }
        return (can_seed && t["seedGoal"] != "never" && j["fileRemovedAfterExtraction"] != true)
            .then_some(("Start seeding", "inspector.startSeeding", 0));
    }
    if choosing(j) {
        Some(("Choose files", "inspector.tab:1", 1))
    } else if j["canResume"] == true {
        Some(("Resume", "inspector.resume", 0))
    } else if j["canPause"] == true || !matches!(state, "cancelled" | "failed" | "paused") {
        Some((
            "Stop",
            if j["canPause"] == true {
                "inspector.stop"
            } else {
                ""
            },
            0,
        ))
    } else {
        None
    }
}

pub(super) fn added(j: &Value, details: &Value) -> Option<String> {
    let stamp = j["createdAt"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| details["addedAt"].as_str().filter(|s| !s.is_empty()))?;
    // Like the list, retain the Host's transmitted wall time.
    let year = stamp.get(..4)?;
    if !year.bytes().all(|b| b.is_ascii_digit())
        || stamp.get(4..5) != Some("-")
        || stamp.get(7..8) != Some("-")
        || stamp.get(13..14) != Some(":")
    {
        return None;
    }
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .get(stamp.get(5..7)?.parse::<usize>().ok()?.checked_sub(1)?)?;
    let day = stamp
        .get(8..10)?
        .parse::<u8>()
        .ok()
        .filter(|&d| (1..=31).contains(&d))?;
    let hour = stamp.get(11..13)?.parse::<u8>().ok().filter(|&h| h < 24)?;
    let minute = stamp.get(14..16)?.parse::<u8>().ok().filter(|&m| m < 60)?;
    let source = j["torrent"]["source"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| details["source"].as_str().filter(|s| !s.is_empty()));
    let from = match source {
        Some("file") => " · from a .torrent file",
        Some("magnet") => " · from a magnet link",
        _ => "",
    };
    Some(format!("{day} {month} {year} {hour:02}:{minute:02}{from}"))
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
    match (
        f.iter().any(|v| v == "utp"),
        f.iter().any(|v| v == "encrypted"),
        f.iter().any(|v| v == "incoming"),
        f.iter().any(|v| v == "seed"),
    ) {
        (true, true, true, true) => "uTP E in seed",
        (true, true, true, false) => "uTP E in",
        (true, true, false, true) => "uTP E seed",
        (true, true, false, false) => "uTP E",
        (true, false, true, true) => "uTP in seed",
        (true, false, true, false) => "uTP in",
        (true, false, false, true) => "uTP seed",
        (true, false, false, false) => "uTP",
        (false, true, true, true) => "TCP E in seed",
        (false, true, true, false) => "TCP E in",
        (false, true, false, true) => "TCP E seed",
        (false, true, false, false) => "TCP E",
        (false, false, true, true) => "TCP in seed",
        (false, false, true, false) => "TCP in",
        (false, false, false, true) => "TCP seed",
        (false, false, false, false) => "TCP",
    }
}

// Only display a validated origin and the two public announce paths.
pub(super) fn tracker_shown(url: &str) -> String {
    fn shown(url: &str) -> Option<String> {
        let (scheme, rest) = url.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "https" | "udp" | "ws" | "wss") {
            return None;
        }
        let rest = rest.split(['?', '#']).next()?;
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let origin = authority.rsplit('@').next()?;
        let tail = if let Some(ip) = origin.strip_prefix('[') {
            let (ip, tail) = ip.split_once(']')?;
            ip.parse::<std::net::Ipv6Addr>().ok()?;
            tail
        } else {
            let end = origin.find(':').unwrap_or(origin.len());
            let host = &origin[..end];
            if host.is_empty()
                || !host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            {
                return None;
            }
            &origin[end..]
        };
        if !tail.is_empty() {
            tail.strip_prefix(':')?.parse::<u16>().ok()?;
        }
        let suffix = match path.trim_end_matches('/') {
            "" => "",
            "announce" => "/announce",
            "announce.php" => "/announce.php",
            _ => "/.",
        };
        Some(format!("{scheme}://{origin}{suffix}"))
    }
    shown(url).unwrap_or_else(|| "Tracker".into())
}

#[test]
fn tracker_labels_only_show_public_parts() {
    for (url, expected) in [
        (
            "https://test:sample@example.org:443/private/announce?x=1",
            "https://example.org:443/.",
        ),
        (
            "udp://[::1]:80/announce/?id=sample",
            "udp://[::1]:80/announce",
        ),
        (
            "https://example.org/announce.php#sample",
            "https://example.org/announce.php",
        ),
        ("udp://example.org?key=test", "udp://example.org"),
        ("https://[::1]invalid/foo", "Tracker"),
        ("broken", "Tracker"),
    ] {
        assert_eq!(tracker_shown(url), expected);
    }
}

fn tracker_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, s)| s);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, s)| s);
    if let Some(rest) = host_port.strip_prefix('[') {
        rest.split_once(']').map_or(host_port, |(inner, _)| inner)
    } else {
        host_port.split(':').next().unwrap_or_default()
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
                "Size" => {
                    let (x, y) = (a["size"].as_u64(), b["size"].as_u64());
                    if x.is_none() != y.is_none() {
                        return x.is_none().cmp(&y.is_none());
                    }
                    x.cmp(&y)
                }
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
                    crate::list::natural(&x.to_lowercase(), &y.to_lowercase())
                }
                "Flags" => crate::list::natural(&flags(a).to_lowercase(), &flags(b).to_lowercase()),
                "Has" | "Down" => {
                    let has = sort.key == "Has";
                    let field = if has { "progress" } else { "downloadRate" };
                    match (a[field].as_f64(), b[field].as_f64()) {
                        (Some(x), Some(y)) => {
                            let (x, y) = if has {
                                (x.clamp(0., 1.), y.clamp(0., 1.))
                            } else {
                                (x, y)
                            };
                            x.total_cmp(&y)
                        }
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
                    let (u1, u2) = (&keys[i].0, &keys[k].0);
                    crate::list::natural(
                        &tracker_host(u1).to_lowercase(),
                        &tracker_host(u2).to_lowercase(),
                    )
                    .then_with(|| {
                        crate::list::natural(
                            &tracker_shown(u1).to_lowercase(),
                            &tracker_shown(u2).to_lowercase(),
                        )
                    })
                }
                "Status" => {
                    let (x, y) = (string(&a["status"]), string(&b["status"]));
                    if x.is_empty() != y.is_empty() {
                        return x.is_empty().cmp(&y.is_empty());
                    }
                    crate::list::natural(
                        &super::label(x).to_lowercase(),
                        &super::label(y).to_lowercase(),
                    )
                }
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
            torrent_controls: Some(true),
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
        assert!(ui.set_waiting_priority(2, "high"));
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

    #[test]
    fn peer_flags_include_encrypted_and_incoming_and_sort_naturally() {
        assert_eq!(
            flags(&json!({"flags":["utp","encrypted","incoming","seed"]})),
            "uTP E in seed"
        );
        assert_eq!(flags(&json!({"flags":["encrypted"]})), "TCP E");
        assert_eq!(flags(&json!({"flags":["incoming"]})), "TCP in");
        assert_eq!(flags(&json!({"flags":["utp","encrypted"]})), "uTP E");
        assert_eq!(
            flags(&json!({"flags":["utp","incoming","seed"]})),
            "uTP in seed"
        );
        assert_eq!(flags(&json!({"flags":[]})), "TCP");

        let mut live = Live::default();
        let rows = [
            json!({"port":1,"client":"qBittorrent 5.10","flags":["utp","encrypted"],"progress":1.5,"downloadRate":10}),
            json!({"port":2,"client":"qBittorrent 5.3","flags":["tcp","incoming"],"progress":1.0,"downloadRate":50}),
            json!({"port":3,"client":"   ","flags":["utp"],"progress":0.5,"downloadRate":100}),
        ];
        // Default: busiest first (port 3, 2, 1).
        assert_eq!(live.peers(&rows, false), [(2, 3), (1, 2), (0, 1)]);
        // Client natural ascending: 5.3 before 5.10, blank last.
        assert!(live.sort(2, "Client"));
        assert_eq!(live.peers(&rows, false), [(1, 2), (0, 1), (2, 3)]);
        // Client descending: 5.10 before 5.3, blank still last.
        assert!(live.sort(2, "Client"));
        assert_eq!(live.peers(&rows, false), [(0, 1), (1, 2), (2, 3)]);
        // Third click clears sort back to busiest first.
        assert!(live.sort(2, "Client"));
        assert_eq!(live.peers(&rows, false), [(2, 3), (1, 2), (0, 1)]);
        // Has clamps progress to 1.0 so port 2 (busier at 1.0) precedes port 1 (1.5 clamped to 1.0).
        assert!(live.sort(2, "Has"));
        assert_eq!(live.peers(&rows, false), [(1, 2), (0, 1), (2, 3)]);
        // Flags case-insensitive natural: "TCP in" < "uTP" < "uTP E".
        assert!(live.sort(2, "Flags"));
        assert_eq!(live.peers(&rows, false), [(1, 2), (2, 3), (0, 1)]);
    }

    #[test]
    fn trackers_sort_ipv6_and_numbered_hosts_naturally_and_keep_blank_status_last() {
        let mut live = Live::default();
        let rows = [
            json!({"url":"https://tracker10.example/announce","tier":0,"status":"working"}),
            json!({"url":"udp://tracker2.example:1337/announce","tier":1,"status":"notContacted"}),
            json!({"url":"http://[2001:db8::2]:6969/announce","tier":2,"status":"error"}),
            json!({"url":"http://[2001:db8::10]:6969/announce","tier":3,"status":"updating"}),
            json!({"url":"http://user:pass@tracker1.example/announce","tier":4,"status":""}),
        ];
        assert!(live.sort(3, "Tracker"));
        assert_eq!(live.trackers(&rows, false), [2, 3, 4, 1, 0]);
        assert!(live.sort(3, "Status"));
        // Displayed labels: Error, Not contacted, Updating, Working; blank last.
        assert_eq!(live.trackers(&rows, false), [2, 1, 3, 0, 4]);
        assert!(live.sort(3, "Status"));
        // Descending: Working, Updating, Not contacted, Error; blank still last.
        assert_eq!(live.trackers(&rows, false), [0, 3, 1, 2, 4]);
    }

    #[test]
    fn removed_completed_files_block_recheck_and_terminal_states_omit_stop_button() {
        let mut job = json!({
            "state":"completed",
            "fileRemovedAfterExtraction":true,
            "torrent":{"hasMetadata":true,"seeding":false,"repairing":false}
        });
        assert_eq!(
            control_reason(&job, "recheck", Some(true)),
            Some("The file was removed after extraction.")
        );
        job["fileRemovedAfterExtraction"] = json!(false);
        assert_eq!(control_reason(&job, "recheck", Some(true)), None);

        for state in ["cancelled", "failed", "paused"] {
            let mut j = json!({"state":state,"torrent":{"hasMetadata":true}});
            assert_eq!(
                torrent_action(&j, true),
                None,
                "{state} without resume/pause"
            );
            j["canResume"] = json!(true);
            assert_eq!(
                torrent_action(&j, true),
                Some(("Resume", "inspector.resume", 0)),
                "{state} with resume"
            );
        }
        let downloading = json!({"state":"downloading","torrent":{"hasMetadata":true}});
        assert_eq!(torrent_action(&downloading, true), Some(("Stop", "", 0)));
    }

    #[test]
    fn added_falls_back_from_empty_strings_and_rejects_malformed_stamps() {
        let job = json!({"createdAt":"","torrent":{"source":""}});
        let details = json!({"addedAt":"2026-11-11T14:02:00Z","source":"magnet"});
        assert_eq!(
            added(&job, &details).as_deref(),
            Some("11 Nov 2026 14:02 · from a magnet link")
        );
        for bad in [
            "2026-00-03T15:09:20Z",
            "2026-01-00T15:09:20Z",
            "2026-01-03T24:09:20Z",
            "2026-01-03T15:60:20Z",
            "not-a-timestamp",
        ] {
            assert_eq!(
                added(&json!({"createdAt":bad,"torrent":{}}), &Value::Null),
                None
            );
        }
    }

    #[test]
    fn missing_file_size_stays_last_in_both_directions() {
        let a = json!({"index":1,"path":"a","size":50,"wanted":true});
        let b = json!({"index":2,"path":"b","wanted":true});
        let c = json!({"index":3,"path":"c","size":10,"wanted":true});
        let rows = [&a, &b, &c];
        let mut live = Live::default();
        assert!(live.sort(1, "Size"));
        assert_eq!(live.files(&rows, false), [0, 2, 1]);
        assert!(live.sort(1, "Size"));
        assert_eq!(live.files(&rows, false), [2, 0, 1]);
    }
}

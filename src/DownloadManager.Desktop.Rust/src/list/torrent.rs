use super::*;
use std::time::{Duration, Instant};

const LIMIT: usize = 200;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn jobs() -> Vec<Value> {
        vec![
            json!({"id":"t","fileName":"a","state":"downloading","torrent":{"hasMetadata":true,"fileCount":201}}),
            json!({"id":"j","fileName":"b"}),
        ]
    }

    #[test]
    fn bounded_host_order_and_child_actions_never_target_file_ids() {
        let jobs = jobs();
        let mut l = List::default();
        l.activate("sort:name", &jobs, false, false);
        assert!(l.activate("torrent-expand:t", &jobs, false, false));
        assert_eq!(l.torrent_reads(&jobs), ["t"]);
        l.track_torrent_read("t", Some("r".into()));
        let files:Vec<_> = (0..201).rev().map(|i| json!({"index":i,"path":format!("dir\\{i}.txt"),"size":3,"done":2,"wanted":i!=199})).collect();
        assert!(l.torrent_reply("r", &json!({"ok":true,"files":files})));
        let order = l.order(&jobs, 0.);
        assert_eq!(order.len(&jobs), 203);
        let row = Job {
            j: &jobs[0],
            list: &l,
            time: 0.,
        };
        let cell = |i, key| l.inline.cell(order.file(i, &jobs).unwrap(), &row, key);
        assert_eq!(cell(1, "name"), "200.txt");
        assert_eq!(cell(1, "status"), "66%");
        assert_eq!(cell(2, "status"), "Skipped");
        assert_eq!(cell(201, "name"), "1 more file: open Progress Details");
        assert!(l.activate("torrent-file:t:200", &jobs, false, false));
        assert_eq!(l.focused_torrent_file(), Some("t"));
        l.move_focus(&jobs, 1, false);
        assert_eq!(l.inline.focus.as_deref(), Some("torrent-file:t:199"));
        assert_eq!(l.selected, HashSet::from(["t".into()]));
        l.activate("row:j", &jobs, false, true);
        assert_eq!(l.selected, HashSet::from(["j".into()]));
        l.activate("torrent-file:t:199", &jobs, true, false);
        assert_eq!(l.selected, HashSet::from(["j".into()]));
        l.activate("torrent-file:t:199", &jobs, false, false);
        l.activate("row:j", &jobs, true, false);
        assert_eq!(l.selected, HashSet::from(["j".into()]));
        l.select_all(&jobs);
        assert_eq!(l.selected, HashSet::from(["t".into(), "j".into()]));
        let saved = l.layout();
        assert!(!saved.to_string().contains(".txt"));
        let mut restored = List::default();
        assert!(restored.restore_layout(&saved));
        restored.reconcile_filtered(&jobs, &jobs[1..]);
        assert!(restored.torrent_reads(&jobs[1..]).is_empty());
        assert_eq!(restored.torrent_reads(&jobs), ["t"]);
    }

    #[test]
    fn late_reply_is_consumed_but_cannot_populate_reopened_row() {
        let mut jobs = jobs();
        let mut l = List::default();
        jobs[0]["torrent"]["hasMetadata"] = false.into();
        assert!(!l.toggle_torrent(&jobs, "t"));
        jobs[0]["torrent"]["hasMetadata"] = true.into();
        for request in ["old", "new"] {
            assert!(l.toggle_torrent(&jobs, "t"));
            assert_eq!(l.torrent_reads(&jobs), ["t"]);
            l.track_torrent_read("t", Some(request.into()));
            if request == "old" {
                assert!(l.toggle_torrent(&jobs, "t"));
            }
        }
        assert!(!l.torrent_reply("inspector", &Value::Null));
        assert!(l.torrent_reply("old", &json!({"ok":true,"files":[{"index":1}]})));
        assert!(l.inline.cache["t"].files.is_none());
        assert!(l.torrent_reply("new", &json!({"ok":true,"files":[]})));
        assert!(l.torrent_reads(&jobs).is_empty());
        l.inline.cache.get_mut("t").unwrap().at -= Duration::from_secs(2);
        assert_eq!(l.torrent_reads(&jobs), ["t"]);
        jobs[0]["state"] = "paused".into();
        assert_eq!(l.torrent_reads(&jobs), ["t"]);
        l.reconcile(&jobs[1..]);
        assert!(l.inline.open.is_empty());
    }
}

pub(super) fn shows_files(job: &Value) -> bool {
    let t = &job["torrent"];
    t["hasMetadata"] == true && t["fileCount"].as_u64().unwrap_or_default() > 1
}

#[derive(Default)]
pub(super) struct Inline {
    /// Only a file-only selection projects onto the parent for job commands.
    pub(super) projected: bool,
    pub(super) open: HashSet<String>,
    pub(super) focus: Option<String>,
    cache: HashMap<String, Read>,
    requests: HashSet<String>,
}

struct Read {
    key: (String, u64, u64, u64),
    at: Instant,
    request: Option<String>,
    files: Option<Vec<Value>>,
    more: usize,
}

pub(super) struct Child {
    parent: usize,
    slot: usize,
    pub(super) key: String,
}

impl Order {
    pub(super) fn file(&self, row: usize, jobs: &[Value]) -> Option<&Child> {
        self.files
            .get(self.at(row).checked_sub(jobs.len() + self.packages.len())?)
    }

    pub(super) fn owner(&self, row: usize, jobs: &[Value]) -> usize {
        self.file(row, jobs)
            .map_or_else(|| self.at(row), |f| f.parent)
    }
}

impl Inline {
    pub(super) fn cache_clear(&mut self) {
        self.cache.clear();
        self.focus = None;
    }
    pub(super) fn retain(&mut self, all: &[Value]) {
        if self.open.is_empty() {
            return;
        }
        let ids: HashSet<_> = all
            .iter()
            .filter(|j| j["torrent"].is_object())
            .map(|j| text(j, "id"))
            .collect();
        self.open.retain(|id| ids.contains(id.as_str()));
        self.cache.retain(|id, _| self.open.contains(id));
        for j in all
            .iter()
            .filter(|j| j["torrent"].is_object() && !shows_files(j))
        {
            self.cache.remove(text(j, "id"));
        }
    }

    pub(super) fn insert_files(
        &self,
        rows: Vec<usize>,
        jobs: &[Value],
        order: &mut Order,
    ) -> Vec<usize> {
        let mut result = Vec::with_capacity(rows.len());
        for parent in rows {
            result.push(parent);
            let Some(j) = jobs.get(parent).filter(|j| shows_files(j)) else {
                continue;
            };
            let id = text(j, "id");
            if !self.open.contains(id) {
                continue;
            }
            let read = self.cache.get(id);
            let files = read.and_then(|r| r.files.as_deref()).unwrap_or_default();
            let mut push = |slot, suffix: &str| {
                result.push(jobs.len() + order.packages.len() + order.files.len());
                order.files.push(Child {
                    parent,
                    slot,
                    key: format!("torrent-file:{id}:{suffix}"),
                });
            };
            if files.is_empty() {
                push(0, "note");
            } else {
                for (slot, file) in files.iter().enumerate() {
                    push(slot, &file["index"].to_string());
                }
                if read.is_some_and(|r| r.more > 0) {
                    push(files.len(), "more");
                }
            }
        }
        result
    }

    pub(super) fn cell(&self, child: &Child, row: &Job<'_>, key: &str) -> String {
        let read = self.cache.get(text(row.j, "id"));
        let files = read.and_then(|r| r.files.as_deref());
        let Some(file) = files.and_then(|v| v.get(child.slot)) else {
            if key != "name" {
                return String::new();
            }
            return match read {
                Some(r) if r.more > 0 => format!(
                    "{} more file{}: open Progress Details",
                    r.more,
                    if r.more == 1 { "" } else { "s" }
                ),
                Some(_) if files.is_some() => "The file list isn't known yet.".into(),
                Some(r) if r.request.is_none() => {
                    "Couldn't get the file list. Close and reopen to retry.".into()
                }
                _ => "Getting the file list.".into(),
            };
        };
        let size = file["size"].as_u64().unwrap_or_default();
        match key {
            "name" => text(file, "path")
                .trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .into(),
            "size" if size > 0 => bytes(size as f64),
            "status" if file["wanted"] != true => "Skipped".into(),
            "status" => match file["done"].as_u64() {
                None => row.status(),
                Some(done) if done >= size => "Done".into(),
                Some(done) => format!("{}%", done as u128 * 100 / size as u128),
            },
            _ => String::new(),
        }
    }
}

impl List {
    pub(super) fn toggle_torrent(&mut self, jobs: &[Value], id: &str) -> bool {
        if !jobs.iter().any(|j| j["id"] == id && shows_files(j))
            || self.order(jobs, now()).find(jobs, id).is_none()
        {
            return false;
        }
        if self.inline.open.remove(id) {
            self.inline.cache.remove(id);
            if self.focus.as_deref() == Some(id) {
                self.inline.focus = None;
                self.inline.projected = false;
            }
            if self
                .anchor
                .as_ref()
                .is_some_and(|s| s.starts_with(&format!("torrent-file:{id}:")))
            {
                self.anchor = Some(id.into());
            }
        } else {
            self.inline.open.insert(id.into());
        }
        true
    }

    pub fn focused_torrent_file(&self) -> Option<&str> {
        self.inline.focus.as_ref()?;
        self.focus
            .as_deref()
            .filter(|id| self.selected.len() == 1 && self.selected.contains(*id))
    }

    pub fn torrent_arrow(&mut self, jobs: &[Value], right: bool) -> bool {
        let Some(id) = self
            .focus
            .clone()
            .filter(|id| self.selected.len() == 1 && self.selected.contains(id))
        else {
            return false;
        };
        if self.inline.focus.is_some() {
            if right {
                return false;
            }
            self.inline.focus = None;
            self.inline.projected = false;
            self.move_focus(jobs, 0, false);
            return true;
        }
        right != self.inline.open.contains(&id) && self.toggle_torrent(jobs, &id)
    }

    /// Call on expansion and visible snapshot changes. Bind every send result, including None.
    pub fn torrent_reads(&mut self, jobs: &[Value]) -> Vec<String> {
        if self.inline.open.is_empty() {
            return vec![];
        }
        let order = self.order(jobs, now());
        let mut due = vec![];
        for i in 0..order.len(jobs) {
            let Some(j) = jobs.get(order.at(i)).filter(|j| shows_files(j)) else {
                continue;
            };
            let id = text(j, "id");
            if !self.inline.open.contains(id) {
                continue;
            }
            let t = &j["torrent"];
            let n = |key: &str| t[key].as_u64().unwrap_or_default();
            let key = (
                text(j, "state").to_owned(),
                n("fileCount"),
                n("wantedCount"),
                n("wantedBytes"),
            );
            if let Some(r) = self.inline.cache.get_mut(id) {
                if r.request.is_some()
                    || r.key == key
                        && !(key.0 == "downloading"
                            && r.files.is_some()
                            && r.at.elapsed() >= Duration::from_secs(2))
                {
                    continue;
                }
                r.key = key;
                r.at = Instant::now();
            } else {
                self.inline.cache.insert(
                    id.into(),
                    Read {
                        key,
                        at: Instant::now(),
                        request: None,
                        files: None,
                        more: 0,
                    },
                );
            }
            due.push(id.to_owned());
        }
        due
    }

    pub fn track_torrent_read(&mut self, id: &str, request: Option<String>) {
        if let Some(key) = &request {
            self.inline.requests.insert(key.clone());
        }
        if let Some(r) = self.inline.cache.get_mut(id) {
            r.request = request;
        }
    }

    /// Only consumes replies to dedicated inline reads; Inspector requests stay independent.
    pub fn torrent_reply(&mut self, request: &str, body: &Value) -> bool {
        if !self.inline.requests.remove(request) {
            return false;
        }
        let Some(r) = self
            .inline
            .cache
            .values_mut()
            .find(|r| r.request.as_deref() == Some(request))
        else {
            return true;
        };
        r.request = None;
        if body["ok"] == true
            && let Some(files) = body["files"].as_array()
        {
            let mut seen = HashSet::new();
            if files
                .iter()
                .take(LIMIT)
                .all(|f| f["index"].as_u64().is_some_and(|i| seen.insert(i)))
            {
                r.files = Some(files.iter().take(LIMIT).cloned().collect());
                r.more = files.len().saturating_sub(LIMIT);
            }
        }
        true
    }

    /// After a file choice (one job), or disconnect/host switch (all jobs).
    pub fn invalidate_torrent_reads(&mut self, id: Option<&str>) {
        if let Some(id) = id {
            self.inline.cache.remove(id);
        } else {
            self.inline.cache.clear();
            self.inline.requests.clear();
        }
    }
}

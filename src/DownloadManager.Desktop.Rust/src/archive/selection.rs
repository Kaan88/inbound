use super::*;
use std::collections::{HashMap, VecDeque};

fn archive_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some((stem, tail)) = lower.rsplit_once('.') else {
        return false;
    };
    match tail {
        "rar" | "7z" | "zip" | "tar" | "tgz" | "tbz" | "tbz2" | "txz" | "tzst" => true,
        "gz" | "bz2" | "xz" | "zst" => stem.ends_with(".tar"),
        _ => match tail.as_bytes() {
            [b'r'..=b'z', b'0'..=b'9', b'0'..=b'9'] => true,
            [b'z', b'1'..=b'9', b'0'..=b'9', b'0'..=b'9'] => true,
            [b'0'..=b'9', b'0'..=b'9', b'0'..=b'9'] => {
                matches!(
                    stem.rsplit_once('.'),
                    Some((_, "7z" | "zip" | "rar" | "tar"))
                )
            }
            _ => false,
        },
    }
}

impl Archive {
    /// IDs are expanded download rows (including package members), never paths.
    pub fn extract_selected(
        &mut self,
        jobs: &[Value],
        ids: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Option<(String, Value)> {
        self.plan(Some(jobs), ids)
    }

    pub(super) fn plan(
        &mut self,
        jobs: Option<&[Value]>,
        ids: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Option<(String, Value)> {
        if self.pending.is_some() || self.visible() || !self.retries.is_empty() {
            return None;
        }
        let listed = jobs.map(|rows| {
            rows.iter()
                .map(|j| (text(j, "id"), j))
                .collect::<HashMap<_, _>>()
        });
        let mut members = HashMap::new();
        for set in &self.sets {
            for id in set["jobIds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                members.insert(id, set);
            }
        }
        let mut seen = HashSet::new();
        let mut sets = HashSet::new();
        let mut fresh = Vec::new();
        let mut retries = VecDeque::new();
        let mut again = false;
        for id in ids {
            let id = id.as_ref();
            if !seen.insert(id.to_owned()) {
                continue;
            }
            let job = listed.as_ref().and_then(|map| map.get(id).copied());
            let set = members.get(id).copied();
            if id.is_empty()
                || listed.is_some() && job.is_none()
                || job.is_some_and(|j| {
                    j["archive"]["id"].is_string()
                        && set.is_none_or(|s| s["id"] != j["archive"]["id"])
                })
            {
                self.notice = "The selection changed. Select the archive downloads again.".into();
                return None;
            }
            if let Some(s) = set {
                if !can_run(s) || text(s, "id").is_empty() {
                    self.notice = match text(s, "state") {
                        "waiting" | "extracting" => "An archive is already waiting or extracting.",
                        _ if s["archivesDeleted"] == true => {
                            "An archive was removed after extraction."
                        }
                        _ if s["needsPassword"] == true => "Enter the archive password first.",
                        _ => "Check the selected extraction records before trying again.",
                    }
                    .into();
                    return None;
                }
                if matches!(text(s, "state"), "failed" | "completed") {
                    again |= s["state"] == "completed";
                    if sets.insert(text(s, "id")) {
                        retries.push_back((text(s, "id").to_owned(), attempt(s)));
                    }
                    continue;
                }
            } else if job.is_some_and(|j| !archive_name(text(j, "fileName"))) {
                self.notice = "Select archive downloads only.".into();
                return None;
            }
            fresh.push(id.to_owned());
        }
        if seen.is_empty() || again && !fresh.is_empty() {
            self.notice = if again {
                "Select already extracted archives separately to extract them again."
            } else {
                "Select an archive download first."
            }
            .into();
            return None;
        }
        self.notice.clear();
        if again && retries.len() == 1 {
            self.show(View::Again, &retries[0].0);
            return None;
        }
        self.retries = retries;
        if again {
            self.show(View::Again, "");
            None
        } else if fresh.is_empty() {
            self.next_request()
        } else {
            self.send("archive.extract", json!({"jobIds":fresh}))
        }
    }

    /// Drain once after each correlated reply. There is only one request in flight.
    pub fn next_request(&mut self) -> Option<(String, Value)> {
        if self.pending.is_some() || self.view == View::Again {
            return None;
        }
        let (id, key) = self.retries.pop_front()?;
        if !self
            .set(&id)
            .is_some_and(|s| can_run(s) && attempt(s) == key)
        {
            self.retries.clear();
            self.notice =
                "Extraction changed. Review the remaining archives before retrying.".into();
            return None;
        }
        self.send("archive.retry", json!({"setId":id}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spanned_zip_accepts_three_digit_parts_from_100_through_999() {
        for name in ["a.z99", "a.z100", "a.Z456", "a.z999"] {
            assert!(archive_name(name), "{name}");
        }
        for name in ["a.z099", "a.z1000", "a.r100", "a.z10a"] {
            assert!(!archive_name(name), "{name}");
        }
    }

    #[test]
    fn validate_entire_selection_then_retry_once_per_set() {
        let mut a = Archive::default();
        let jobs = [
            json!({"id":"a","fileName":"one.TAR.ZST"}),
            json!({"id":"b"}),
            json!({"id":"c"}),
            json!({"id":"d","fileName":"note.txt"}),
            json!({"id":"e","fileName":"part.zip.001"}),
        ];
        a.update(&[json!({"id":"split","jobIds":["b","c"],"state":"failed"})]);
        for bad in ["d", "gone", ""] {
            assert!(a.extract_selected(&jobs, ["a", "b", bad]).is_none());
            assert!(a.next_request().is_none());
        }
        assert_eq!(
            a.extract_selected(&jobs, ["a", "b", "c", "a", "e"]),
            Some(("archive.extract".into(), json!({"jobIds":["a","e"]})))
        );
        assert!(a.next_request().is_none());
        a.reply("archive.extractResult", &json!({"ok":true,"sets":[{}]}));
        assert_eq!(
            a.next_request(),
            Some(("archive.retry".into(), json!({"setId":"split"})))
        );
        a.reply("archive.actionResult", &json!({"ok":true}));
        assert!(a.next_request().is_none());
    }

    #[test]
    fn cancelled_confirmation_and_refused_requests_leave_no_queued_retries() {
        let mut a = Archive::default();
        let jobs = [json!({"id":"a"}), json!({"id":"b"})];
        let mut sets = [
            json!({"id":"one","state":"completed","jobIds":["a"]}),
            json!({"id":"two","state":"failed","jobIds":["b"]}),
        ];
        a.update(&sets);
        assert!(a.extract_selected(&jobs, ["a", "b"]).is_none() && a.visible());
        a.action(CLOSE);
        assert!(a.next_request().is_none());
        sets[0]["state"] = json!("failed");
        a.update(&sets);
        assert_eq!(
            a.extract_selected(&jobs, ["a", "b"]).unwrap().1,
            json!({"setId":"one"})
        );
        a.reply(
            "archive.actionResult",
            &json!({"ok":false,"error":"Unavailable"}),
        );
        assert!(a.next_request().is_none());
        assert_eq!(a.notice, "Unavailable");
    }

    #[test]
    fn repeat_requires_confirmation_and_current_attempt() {
        let mut a = Archive::default();
        let jobs = [json!({"id":"a"}), json!({"id":"b"})];
        let mut sets = [
            json!({"id":"one","state":"completed","jobIds":["a"]}),
            json!({"id":"two","state":"failed","jobIds":["b"],"needsPassword":true}),
        ];
        a.update(&sets);
        assert!(a.extract_selected(&jobs, ["a", "b"]).is_none() && !a.visible());
        sets[1]["hasPassword"] = json!(true);
        a.update(&sets);
        assert!(a.extract_selected(&jobs, ["a", "b"]).is_none() && a.visible());
        assert!(a.next_request().is_none());
        assert_eq!(
            a.action("archive.confirm").unwrap().1,
            json!({"setId":"one"})
        );
        sets[1]["attempts"] = json!(2);
        a.update(&sets);
        a.reply("archive.actionResult", &json!({"ok":true}));
        assert!(a.next_request().is_none() && !a.notice.is_empty());
    }
}

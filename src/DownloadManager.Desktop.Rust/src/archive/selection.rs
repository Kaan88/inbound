use super::*;
use std::collections::{HashMap, VecDeque};

pub(super) fn archive_name(name: &str) -> bool {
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

#[derive(Default)]
pub(super) struct Review {
    // Keep only selection identity, never whole job snapshots.
    rows: HashMap<String, (String, Option<String>, bool)>,
    fresh: Vec<String>,
    retries: VecDeque<(String, String)>,
    repeats: usize,
    skipped: usize,
}

impl Review {
    pub(super) fn hint(&self) -> String {
        let mut lines = vec![format!(
            "Selected downloads: {} · {} skipped (not archives or unavailable).",
            self.rows.len(),
            self.skipped
        )];
        if !self.fresh.is_empty() {
            lines.push(format!("Downloads to extract: {}.", self.fresh.len()));
        }
        let failed = self.retries.len() - self.repeats;
        if failed > 0 {
            lines.push(format!("Failed archives to retry: {failed}."));
        }
        if self.repeats > 0 {
            lines.push(format!(
                "Already extracted archives to extract again: {}. Options → Extraction controls what happens to existing files.",
                self.repeats
            ));
        }
        lines.join("\n")
    }

    pub(super) fn button(&self) -> &'static str {
        if self.repeats > 0 {
            "Extract again"
        } else {
            "Extract"
        }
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

    fn selection(
        &self,
        jobs: Option<&[Value]>,
        ids: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Result<Review, String> {
        const STALE: &str = "The selection changed. Select the archive downloads again.";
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
        let mut review = Review::default();
        let mut sets = HashSet::new();
        let mut reason = "Select an archive download first.";
        for id in ids {
            let id = id.as_ref();
            if review.rows.contains_key(id) {
                continue;
            }
            let job = listed.as_ref().and_then(|map| map.get(id).copied());
            let set = members.get(id).copied();
            if id.trim().is_empty()
                || listed.is_some() && job.is_none()
                || set.is_some_and(|s| text(s, "id").trim().is_empty())
                || job.is_some_and(|j| {
                    j["archive"]["id"].is_string()
                        && set.is_none_or(|s| s["id"] != j["archive"]["id"])
                })
            {
                return Err(STALE.into());
            }
            let name = job.map_or("", |j| text(j, "fileName"));
            review.rows.insert(
                id.to_owned(),
                (name.to_owned(), set.map(attempt), set.is_none_or(can_run)),
            );
            if let Some(s) = set {
                if !can_run(s) {
                    reason = match text(s, "state") {
                        "waiting" | "extracting" => "An archive is already waiting or extracting.",
                        _ if s["archivesDeleted"] == true => {
                            "An archive was removed after extraction."
                        }
                        _ if s["needsPassword"] == true => "Enter the archive password first.",
                        _ => "Check the selected extraction records before trying again.",
                    };
                    if jobs.is_none() {
                        return Err(reason.into());
                    }
                    review.skipped += 1;
                    continue;
                }
                if matches!(text(s, "state"), "failed" | "completed") {
                    if sets.insert(text(s, "id")) {
                        review.repeats += usize::from(s["state"] == "completed");
                        review
                            .retries
                            .push_back((text(s, "id").to_owned(), attempt(s)));
                    }
                    continue;
                }
            } else if job.is_some() && !archive_name(name) {
                review.skipped += 1;
                continue;
            }
            review.fresh.push(id.to_owned());
        }
        if review.rows.is_empty() {
            return Err(reason.into());
        }
        if review.fresh.is_empty() && review.retries.is_empty() {
            return Err(format!("{} skipped. {reason}", review.skipped));
        }
        Ok(review)
    }

    pub(super) fn plan(
        &mut self,
        jobs: Option<&[Value]>,
        ids: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Option<(String, Value)> {
        if self.pending.is_some() || self.visible() || !self.retries.is_empty() {
            return None;
        }
        let review = match self.selection(jobs, ids) {
            Ok(review) => review,
            Err(message) => {
                self.notice = message;
                return None;
            }
        };
        self.notice.clear();
        if review.repeats > 0 || review.skipped > 0 {
            if jobs.is_some() {
                self.show(View::Again, "");
                self.review = Some(review);
            } else if !review.fresh.is_empty() {
                self.notice =
                    "Select already extracted archives separately to extract them again.".into();
            } else if review.retries.len() == 1 {
                self.show(View::Again, &review.retries[0].0);
            } else {
                self.show(View::Again, "");
                self.retries = review.retries;
            }
            return None;
        }
        self.start_selection(review)
    }

    pub fn confirm_selection(
        &mut self,
        jobs: &[Value],
        ids: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Option<(String, Value)> {
        if self.view != View::Again || self.pending.is_some() {
            return None;
        }
        let review = self.review.take()?;
        self.show(View::Closed, "");
        // Selection order can change when the list rehashes. Compare each row's
        // identity, attempt and eligibility, then dispatch in the reviewed order.
        if !self
            .selection(Some(jobs), ids)
            .is_ok_and(|now| now.rows == review.rows)
        {
            self.notice = "The selection changed. Review the archives and try again.".into();
            return None;
        }
        self.start_selection(review)
    }

    fn start_selection(&mut self, review: Review) -> Option<(String, Value)> {
        self.retries = review.retries;
        if review.fresh.is_empty() {
            self.next_request()
        } else {
            self.send("archive.extract", json!({"jobIds":review.fresh}))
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

    fn password_plan(
        &self,
        jobs: &[Value],
        groups: &[Value],
        package: Option<&str>,
        ids: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Result<PasswordPlan, &'static str> {
        if self.pending.is_some() || self.visible() {
            return Err("");
        }
        if let Some(pkg_id) = package.filter(|s| !s.trim().is_empty()) {
            let Some(scope) = PackageScope::capture(pkg_id, groups, &self.sets) else {
                return Err("The package changed. Review its archives and try again.");
            };
            let mut has_outside = false;
            for id in ids {
                let id = id.as_ref();
                if !id.trim().is_empty() && !scope.jobs.contains(id) {
                    has_outside = true;
                    break;
                }
            }
            if has_outside {
                return Err("Select one archive download or package to set its password.");
            }
            let mut listed_members = 0usize;
            let mut archive_members = 0usize;
            for job in jobs {
                if scope.jobs.contains(text(job, "id")) {
                    listed_members += 1;
                    if job["fileRemovedAfterExtraction"] != true
                        && archive_name(text(job, "fileName"))
                    {
                        archive_members += 1;
                    }
                }
            }
            if listed_members > 0 && archive_members == 0 && scope.sets.is_empty() {
                return Err("Select an archive download or package first.");
            }
            let saved = groups
                .iter()
                .find(|g| g["id"] == pkg_id)
                .is_some_and(|g| g["hasArchivePassword"] == true);
            return Ok(PasswordPlan::Package {
                id: pkg_id.to_owned(),
                saved,
            });
        }

        let listed: HashMap<&str, &Value> = jobs.iter().map(|j| (text(j, "id"), j)).collect();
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
        let mut selected_jobs = Vec::new();
        let mut sets = HashSet::new();
        let mut single_set: Option<&Value> = None;
        for id in ids {
            let id = id.as_ref();
            if !seen.insert(id.to_owned()) {
                continue;
            }
            let job = listed.get(id).copied();
            let set = members.get(id).copied();
            if id.trim().is_empty()
                || job.is_none()
                || set.is_some_and(|s| text(s, "id").trim().is_empty())
                || job.is_some_and(|j| {
                    j["archive"]["id"].is_string()
                        && set.is_none_or(|s| s["id"] != j["archive"]["id"])
                })
            {
                return Err("The selection changed. Select the archive downloads again.");
            }
            let job = job.unwrap();
            if let Some(s) = set {
                if sets.insert(text(s, "id")) {
                    single_set = Some(s);
                }
            }
            selected_jobs.push((id.to_owned(), job, set));
        }

        if selected_jobs.is_empty() {
            return Err("Select an archive download first.");
        }
        if sets.len() > 1 {
            return Err("Select one archive download or package to set its password.");
        }
        if let Some(one) = single_set {
            if selected_jobs
                .iter()
                .all(|(_, _, set)| set.is_some_and(|s| s["id"] == one["id"]))
            {
                if !editable(one) {
                    return Err("That archive cannot take a password right now.");
                }
                return Ok(PasswordPlan::Set {
                    id: text(one, "id").to_owned(),
                });
            }
            return Err("Select one archive download or package to set its password.");
        }

        // Single download with no archive record yet: allow saving a password in advance by filePath.
        if let [(job_id, job, None)] = selected_jobs.as_slice() {
            if job["fileRemovedAfterExtraction"] == true {
                return Err("That archive was removed after extraction.");
            }
            let path = text(job, "finalFilePath").trim();
            let Some(path_name) = file_name_of(path) else {
                return Err("That download does not have a full archive path yet.");
            };
            let file_name = text(job, "fileName");
            let check_name = if file_name.is_empty() {
                path_name
            } else {
                file_name
            };
            if !archive_name(check_name) || !archive_name(path_name) {
                return Err("Select an archive download first.");
            }
            return Ok(PasswordPlan::File {
                job_id: job_id.clone(),
                path: path.to_owned(),
                name: check_name.to_owned(),
            });
        }
        Err("Select one archive download or package to set its password.")
    }

    /// True when the current selection can open the archive password sheet
    /// (single package, single editable set, or single archive download in advance).
    pub fn can_password_selected(
        &self,
        jobs: &[Value],
        groups: &[Value],
        package: Option<&str>,
        ids: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> bool {
        self.password_plan(jobs, groups, package, ids).is_ok()
    }

    /// Open the archive password sheet for the current selection (package, set,
    /// or single archive download by its full `finalFilePath` before extraction).
    pub fn password_selected(
        &mut self,
        jobs: &[Value],
        groups: &[Value],
        package: Option<&str>,
        ids: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> bool {
        match self.password_plan(jobs, groups, package, ids) {
            Ok(PasswordPlan::Package { id, saved }) => {
                self.open_package(&id, groups, saved);
                self.visible()
            }
            Ok(PasswordPlan::Set { id }) => {
                self.open(&id);
                self.visible()
            }
            Ok(PasswordPlan::File { job_id, path, name }) => {
                self.open_file_password(path, Some(name), Some(job_id))
            }
            Err(message) => {
                if !message.is_empty() {
                    self.notice = message.into();
                }
                false
            }
        }
    }
}

enum PasswordPlan {
    Package {
        id: String,
        saved: bool,
    },
    Set {
        id: String,
    },
    File {
        job_id: String,
        path: String,
        name: String,
    },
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
        for bad in ["gone", ""] {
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
    fn chained_retry_waits_for_refresh_and_rejects_changed_attempts_and_errors() {
        for error in [false, true] {
            let mut a = Archive::default();
            let mut sets = [
                json!({"id":"one","state":"failed","jobIds":["a"]}),
                json!({"id":"two","state":"failed","jobIds":["b"],"attempts":1}),
            ];
            a.update(&sets);
            let jobs = [json!({"id":"a"}), json!({"id":"b"})];
            assert_eq!(
                a.extract_selected(&jobs, ["a", "b"]).unwrap().1["setId"],
                "one"
            );
            a.reply("archive.actionResult", &json!({"ok":true}));
            assert_eq!(a.refresh_before_retry().unwrap().0, "archive.list");
            assert!(a.next_request().is_none());
            if error {
                a.reply("error", &Value::Null);
            } else {
                sets[1]["attempts"] = json!(2);
                a.reply("archive.listResult", &json!({"sets":sets}));
                a.update(&sets);
            }
            assert!(a.next_request().is_none());
            assert!(!a.notice.is_empty() && a.retries.is_empty());
        }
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
        assert!(a.extract_selected(&jobs, ["a", "b"]).is_none() && a.visible());
        assert!(a.review.as_ref().unwrap().hint().contains("1 skipped"));
        sets[1]["hasPassword"] = json!(true);
        a.update(&sets);
        assert!(a.confirm_selection(&jobs, ["a", "b"]).is_none());
        assert!(!a.visible() && !a.notice.is_empty());
        assert!(a.extract_selected(&jobs, ["a", "b"]).is_none() && a.visible());
        assert!(a.next_request().is_none());
        assert_eq!(
            a.confirm_selection(&jobs, ["a", "b"]).unwrap().1,
            json!({"setId":"one"})
        );
        sets[1]["attempts"] = json!(2);
        a.update(&sets);
        a.reply("archive.actionResult", &json!({"ok":true}));
        assert!(a.next_request().is_none() && !a.notice.is_empty());
    }

    #[test]
    fn mixed_review_counts_unique_skips_and_confirms_before_any_request() {
        let mut a = Archive::default();
        let jobs = [
            json!({"id":"new","fileName":"new.zip"}),
            json!({"id":"note","fileName":"note.txt"}),
            json!({"id":"busy"}),
            json!({"id":"part1"}),
            json!({"id":"part2"}),
        ];
        a.update(&[
            json!({"id":"done","state":"completed","jobIds":["part1","part2"]}),
            json!({"id":"active","state":"extracting","jobIds":["busy"]}),
        ]);
        let ids = ["new", "note", "note", "busy", "part1", "part2"];
        assert!(a.extract_selected(&jobs, ids).is_none());
        let review = a.review.as_ref().unwrap();
        assert!(review.hint().contains("5 · 2 skipped"));
        assert_eq!(review.button(), "Extract again");
        assert!(a.next_request().is_none());
        assert_eq!(
            a.confirm_selection(&jobs, ids.into_iter().rev()),
            Some(("archive.extract".into(), json!({"jobIds":["new"]})))
        );
        assert!(a.next_request().is_none());
        a.reply("archive.extractResult", &json!({"ok":true,"sets":[{}]}));
        assert_eq!(
            a.next_request(),
            Some(("archive.retry".into(), json!({"setId":"done"})))
        );
        a.reply("archive.actionResult", &json!({"ok":true}));
        assert!(a.next_request().is_none());
    }

    #[test]
    fn updated_repeat_attempt_blocks_even_the_fresh_request() {
        let mut a = Archive::default();
        let jobs = [json!({"id":"a","fileName":"one.zip"}), json!({"id":"b"})];
        let mut set = json!({"id":"done","state":"completed","jobIds":["b"],"attempts":1});
        a.update(&[set.clone()]);
        assert!(a.extract_selected(&jobs, ["a", "b"]).is_none());
        set["attempts"] = json!(2);
        a.update(&[set]);
        assert!(a.confirm_selection(&jobs, ["a", "b"]).is_none());
        assert!(!a.visible() && !a.notice.is_empty());
        assert!(a.next_request().is_none());
    }

    #[test]
    fn mixed_review_rejects_stale_jobs_and_cancelled_confirmation() {
        let mut a = Archive::default();
        let jobs = [
            json!({"id":"a","fileName":"one.zip"}),
            json!({"id":"b","fileName":"note.txt"}),
        ];
        assert!(a.extract_selected(&jobs, ["b"]).is_none());
        assert!(!a.visible() && a.notice.contains("1 skipped"));
        for changed in [
            json!({"id":"gone"}),
            json!({"id":"a","fileName":"other.zip"}),
            json!({"id":"a","fileName":"one.zip","archive":{"id":"stale"}}),
        ] {
            assert!(a.extract_selected(&jobs, ["a", "b"]).is_none());
            assert_eq!(a.review.as_ref().unwrap().button(), "Extract");
            let current = [changed, jobs[1].clone()];
            assert!(a.confirm_selection(&current, ["a", "b"]).is_none());
            assert!(!a.visible() && !a.notice.is_empty());
            assert!(a.next_request().is_none());
        }
        assert!(a.extract_selected(&jobs, ["a", "b"]).is_none());
        a.action(CLOSE);
        assert!(a.confirm_selection(&jobs, ["a", "b"]).is_none());
        assert!(a.review.is_none());
    }

    #[test]
    fn password_selected_covers_advance_file_set_and_package_with_live_guards() {
        // 1. Single downloading archive job with no set yet -> advance filePath password (local + remote Linux path).
        for (remote, path) in [
            (false, r"D:\Downloads\pack.part1.rar"),
            (true, "/srv/pack.7z.001"),
        ] {
            let mut a = Archive::default();
            a.configure(remote, true);
            let name = path.rsplit(['/', '\\']).next().unwrap();
            let jobs = [json!({"id":"j1","fileName":name,"finalFilePath":path})];
            assert!(a.can_password_selected(&jobs, &[], None, ["j1"]));
            assert!(a.password_selected(&jobs, &[], None, ["j1"]));
            assert!(a.view == View::Password && a.field.field().is_secret());
            assert!(a.action(FORGET).is_none());
            a.field.field_mut().set_text("early-pw");
            assert_eq!(
                a.action(SUBMIT),
                Some((
                    "archive.setPassword".into(),
                    json!({"filePath":path,"password":"early-pw"})
                ))
            );
            assert!(a.field.is_empty());
        }

        // 2. Job change or non-editable set closes open advance password and wipes draft.
        let mut a = Archive::default();
        let jobs = [json!({"id":"j1","fileName":"early.zip","finalFilePath":r"C:\dl\early.zip"})];
        assert!(a.password_selected(&jobs, &[], None, ["j1"]));
        a.field.field_mut().set_text("draft");
        a.sync_jobs(&[
            json!({"id":"j1","fileName":"early.zip","finalFilePath":r"C:\dl\moved.zip"}),
        ]);
        assert!(!a.visible() && a.field.is_empty() && !a.notice.is_empty());

        assert!(a.password_selected(&jobs, &[], None, ["j1"]));
        a.field.field_mut().set_text("draft2");
        a.update(&[json!({"id":"s1","jobIds":["j1"],"state":"completed"})]);
        assert!(!a.visible() && a.field.is_empty() && !a.notice.is_empty());

        // 3. Multi-volume jobs of one editable set open set-scoped password; completed/extracting rejected.
        let mut a = Archive::default();
        let jobs = [
            json!({"id":"v1","fileName":"movie.part1.rar","finalFilePath":r"C:\dl\movie.part1.rar"}),
            json!({"id":"v2","fileName":"movie.part2.rar","finalFilePath":r"C:\dl\movie.part2.rar"}),
            json!({"id":"txt","fileName":"readme.txt","finalFilePath":r"C:\dl\readme.txt"}),
            json!({"id":"rel","fileName":"bad.zip","finalFilePath":"bad.zip"}),
            json!({"id":"gone","fileName":"old.zip","finalFilePath":r"C:\dl\old.zip","fileRemovedAfterExtraction":true}),
        ];
        a.update(&[
            json!({"id":"set1","jobIds":["v1","v2"],"state":"downloading","hasPassword":true}),
        ]);
        assert!(a.can_password_selected(&jobs, &[], None, ["v1", "v2"]));
        assert!(a.password_selected(&jobs, &[], None, ["v1", "v2"]));
        assert_eq!(
            a.action(FORGET),
            Some((
                "archive.setPassword".into(),
                json!({"setId":"set1","password":""})
            ))
        );
        a.reply("archive.actionResult", &json!({"ok":true}));
        for bad in [
            &["txt"][..],
            &["rel"][..],
            &["gone"][..],
            &["v1", "txt"][..],
        ] {
            assert!(!a.can_password_selected(&jobs, &[], None, bad.iter().copied()));
        }

        // 4. Package selection requires archive eligibility and rejects outside members.
        let groups = [
            json!({"id":"pkg","name":"Release","jobIds":["v1","v2"]}),
            json!({"id":"plain","name":"Notes","jobIds":["txt"]}),
        ];
        assert!(a.can_password_selected(&jobs, &groups, Some("pkg"), ["v1", "v2"]));
        assert!(!a.can_password_selected(&jobs, &groups, Some("pkg"), ["v1", "txt"]));
        assert!(!a.can_password_selected(&jobs, &groups, Some("plain"), ["txt"]));
        assert!(a.password_selected(&jobs, &groups, Some("pkg"), ["v1", "v2"]));
        a.field.field_mut().set_text("pkg-pw");
        assert_eq!(
            a.action_with_groups(SUBMIT, &groups),
            Some((
                "archive.setPassword".into(),
                json!({"packageId":"pkg","password":"pkg-pw"})
            ))
        );
    }
}

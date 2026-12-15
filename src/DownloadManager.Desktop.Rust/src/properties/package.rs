use super::{Page, Properties, Value, text};
use std::collections::{HashMap, HashSet};

// Keep the original membership and reveal target independent of selection,
// subsequent group edits, and the order of the Host's job list.
pub(super) struct Package {
    pub name: String,
    pub folder: String,
    members: Vec<String>,
    reveal: Option<usize>,
    pub failed: usize,
    pub cancelled: usize,
}

impl Package {
    fn snapshot(group: &Value, jobs: &[Value]) -> Option<Self> {
        let ids = group["jobIds"].as_array()?;
        if ids.len() < 2 {
            return None;
        }
        let mut wanted = HashSet::with_capacity(ids.len());
        for id in ids {
            let id = id.as_str()?;
            if id.trim().is_empty() || !wanted.insert(id) {
                return None;
            }
        }
        let mut by_id = HashMap::with_capacity(ids.len());
        for job in jobs {
            let id = text(job, "id");
            if wanted.contains(id) && by_id.insert(id, job).is_some() {
                return None;
            }
        }
        let mut result = Self {
            name: group["name"].as_str().unwrap_or("Package").into(),
            folder: String::new(),
            members: Vec::with_capacity(ids.len()),
            reveal: None,
            failed: 0,
            cancelled: 0,
        };
        for id in ids {
            let id = id.as_str()?;
            let job = *by_id.get(id)?;
            match text(job, "state") {
                "completed" => {
                    if result.reveal.is_none() && job["fileRemovedAfterExtraction"] != true {
                        result.reveal = Some(result.members.len());
                        result.folder = text(job, "destinationDirectory").into();
                    }
                }
                "failed" => result.failed += 1,
                "cancelled" => result.cancelled += 1,
                _ => return None,
            }
            result.members.push(id.into());
        }
        (result.completed() > 0).then_some(result)
    }

    pub fn target(&self) -> Option<&str> {
        Some(&self.members[self.reveal?])
    }

    fn completed(&self) -> usize {
        self.members.len() - self.failed - self.cancelled
    }

    pub fn fraction(&self) -> f64 {
        self.completed() as f64 / self.members.len() as f64
    }

    pub fn metrics(&self) -> [(&'static str, String); 4] {
        [
            ("Files", self.members.len().to_string()),
            ("Completed", self.completed().to_string()),
            ("Failed", self.failed.to_string()),
            ("Cancelled", self.cancelled.to_string()),
        ]
    }

    pub fn title(&self) -> String {
        let total = self.members.len();
        if self.failed > 0 {
            format!("Package finished, {} of {total} files failed", self.failed)
        } else if self.cancelled > 0 {
            format!(
                "Package finished, {} of {total} files cancelled",
                self.cancelled
            )
        } else {
            "Package complete".into()
        }
    }

    pub fn summary(&self) -> String {
        let mut line = format!(
            "{} of {} files complete",
            self.completed(),
            self.members.len()
        );
        if self.failed > 0 {
            line.push_str(&format!(" · {} failed", self.failed));
        }
        if self.cancelled > 0 {
            line.push_str(&format!(" · {} cancelled", self.cancelled));
        }
        line
    }
}

impl Properties {
    pub fn open_package(&mut self, group: &Value, jobs: &[Value], settings: &Value) {
        self.open_package_for(group, jobs, settings, &Value::Null);
    }

    pub fn open_package_for(
        &mut self,
        group: &Value,
        jobs: &[Value],
        settings: &Value,
        hello: &Value,
    ) {
        if self.visible() {
            return;
        }
        let Some(package) = Package::snapshot(group, jobs) else {
            return;
        };
        *self = Self {
            page: Page::Package,
            focus: super::CANCEL.into(),
            scope: super::Scope::new(hello, settings),
            package: Some(package),
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mixed_finish_freezes_members_and_retries_only_the_original_target() {
        let mut group = json!({"name":"Batch","jobIds":["f","b","a","c"]});
        let mut jobs = vec![
            json!({"id":"outside","state":"completed"}),
            json!({"id":"a","state":"completed"}),
            json!({"id":"b","state":"completed","destinationDirectory":"D:\\batch"}),
            json!({"id":"c","state":"cancelled"}),
            json!({"id":"f","state":"failed"}),
        ];
        let mut d = Properties::default();
        d.open_package(&group, &jobs, &Value::Null);
        group["jobIds"] = json!(["outside", "a"]);
        jobs.remove(2);
        d.open_package(&group, &jobs, &Value::Null);
        let p = d.package.as_ref().unwrap();
        assert_eq!(p.title(), "Package finished, 1 of 4 files failed");
        assert_eq!(
            p.summary(),
            "2 of 4 files complete · 1 failed · 1 cancelled"
        );
        assert_eq!(p.folder, "D:\\batch");
        for id in ["delete", "confirm", "open", "openWith", "hide"] {
            assert!(d.action(&format!("properties.{id}")).is_none());
            assert!(d.page == Page::Package);
        }
        let request = ("job.reveal".into(), json!({"jobId":"b"}));
        assert_eq!(d.action("properties.folder").unwrap(), request);
        d.reply("host.actionResult", &json!({"ok":false,"error":"Missing"}));
        assert_eq!(d.notice, "Missing");
        assert_eq!(d.action("properties.folder").unwrap(), request);
        d.action(crate::properties::CANCEL);
        assert!(!d.visible());
    }

    #[test]
    fn incomplete_or_ambiguous_packages_do_not_open() {
        let mut d = Properties::default();
        let group = json!({"jobIds":["a","b"]});
        let a = json!({"id":"a","state":"completed"});
        let b = json!({"id":"b","state":"failed"});
        for jobs in [
            vec![a.clone()],
            vec![a.clone(), a.clone(), b.clone()],
            vec![a.clone(), json!({"id":"b","state":"paused"})],
            vec![json!({"id":"a","state":"cancelled"}), b],
        ] {
            d.open_package(&group, &jobs, &Value::Null);
            assert!(!d.visible());
        }
        d.open_package(&json!({"jobIds":["a","a"]}), &[a], &Value::Null);
        assert!(!d.visible());
    }

    #[test]
    fn removed_archives_count_as_completed_but_cannot_be_revealed() {
        let mut d = Properties::default();
        let group = json!({"jobIds":["a","b"]});
        let mut jobs = [
            json!({"id":"a","state":"completed","fileRemovedAfterExtraction":true}),
            json!({"id":"b","state":"cancelled"}),
        ];
        d.open_package(&group, &jobs, &Value::Null);
        assert_eq!(
            d.package.as_ref().unwrap().title(),
            "Package finished, 1 of 2 files cancelled"
        );
        assert!(d.action("properties.folder").is_none());
        d.action(crate::properties::CANCEL);
        jobs[1]["state"] = json!("completed");
        d.open_package(&group, &jobs, &Value::Null);
        assert_eq!(d.package.as_ref().unwrap().title(), "Package complete");
        assert_eq!(d.action("properties.folder").unwrap().1["jobId"], "b");
    }
}

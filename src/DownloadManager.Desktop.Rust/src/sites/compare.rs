//! Filter the two listings without reordering DTOs or renumbering row commands.
use super::*;
use crate::list::timestamp;
use std::collections::HashMap;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Diff,
    Newer,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Running,
    Failed,
    Done,
}

impl Tab {
    fn of(batch: &Value) -> Self {
        match text(batch, "state") {
            "failed" => Self::Failed,
            "done" | "canceled" => Self::Done,
            _ => Self::Running,
        }
    }
}

#[derive(Default)]
pub(super) struct Filters {
    filter: Filter,
    tab: Tab,
}

pub(super) struct Batches<'a> {
    pub items: Vec<&'a Value>,
    labels: [String; 3],
    tab: Tab,
}

impl Filters {
    pub(super) fn batches<'a>(&self, transfers: &'a [Value]) -> Batches<'a> {
        let mut counts = [0; 3];
        let mut items = Vec::new();
        for batch in transfers {
            let tab = Tab::of(batch);
            counts[tab as usize] += 1;
            if tab == self.tab {
                items.push(batch);
            }
        }
        let [running, failed, done] = counts;
        Batches {
            items,
            labels: [
                format!("Running and waiting ({running})"),
                format!("Failed ({failed})"),
                format!("Done ({done})"),
            ],
            tab: self.tab,
        }
    }
}

impl Batches<'_> {
    pub(super) fn buttons(&self) -> [(&str, &str, bool); 3] {
        [
            ("tab:running", &self.labels[0], self.tab == Tab::Running),
            ("tab:failed", &self.labels[1], self.tab == Tab::Failed),
            ("tab:done", &self.labels[2], self.tab == Tab::Done),
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Unknown,
    Folder,
    Same,
    Only,
    Different,
    RemoteNewer,
    LocalNewer,
}

impl Status {
    fn label(self, local: bool) -> &'static str {
        match self {
            Self::Unknown => "",
            Self::Folder => "Folder",
            Self::Same => "Same",
            Self::Only if local => "Local only",
            Self::Only => "Not on PC",
            Self::Different => "Different",
            Self::RemoteNewer if local => "Older here",
            Self::RemoteNewer => "Newer",
            Self::LocalNewer if local => "Newer here",
            Self::LocalNewer => "Older",
        }
    }

    fn matches(self, filter: Filter) -> bool {
        match filter {
            Filter::All => true,
            Filter::Diff => matches!(
                self,
                Self::Only | Self::Different | Self::RemoteNewer | Self::LocalNewer
            ),
            Filter::Newer => self == Self::RemoteNewer,
        }
    }
}

fn compare_files(local: &Value, remote: &Value) -> Status {
    if folder(local) != folder(remote) {
        return Status::Different;
    }
    if folder(local) {
        return Status::Folder;
    }
    // Same timestamp tolerance as SiteHere.Slack. A larger file isn't necessarily newer.
    if let (Some(l), Some(r)) = (
        timestamp(text(local, "modified")),
        timestamp(text(remote, "modified")),
    ) {
        if r - l > 2. {
            return Status::RemoteNewer;
        }
        if l - r > 2. {
            return Status::LocalNewer;
        }
    }
    match (local["size"].as_u64(), remote["size"].as_u64()) {
        (Some(l), Some(r)) if l == r => Status::Same,
        (Some(_), Some(_)) => Status::Different,
        _ => Status::Unknown,
    }
}

type Rows = Vec<(usize, &'static str)>;

pub(super) struct Comparison {
    pub local: Rows,
    pub remote: Rows,
    filter: Filter,
    diff: String,
    newer: String,
}

impl Comparison {
    pub(super) fn buttons(&self) -> [(&str, &str, bool); 3] {
        [
            ("filter:all", "All items", self.filter == Filter::All),
            ("filter:diff", &self.diff, self.filter == Filter::Diff),
            ("filter:newer", &self.newer, self.filter == Filter::Newer),
        ]
    }
}

fn visible(pane: &mut Pane, statuses: &[Status], filter: Filter, local: bool) -> Rows {
    // A new listing can change the comparison on the opposite side too.
    pane.picked
        .retain(|&i| statuses.get(i).is_some_and(|s| s.matches(filter)));
    statuses
        .iter()
        .enumerate()
        .filter(|(_, s)| s.matches(filter))
        .map(|(i, s)| (i, s.label(local)))
        .collect()
}

impl Sites {
    pub(super) fn filter_action(&mut self, id: &str) -> bool {
        if self.expanded {
            let tab = match id {
                "tab:running" => Some(Tab::Running),
                "tab:failed" => Some(Tab::Failed),
                "tab:done" => Some(Tab::Done),
                _ => None,
            };
            if let Some(tab) = tab {
                if tab != self.filters.tab {
                    self.filters.tab = tab;
                    self.transfer_scroll = 0;
                    self.detail.clear();
                    self.files.clear();
                }
                return true;
            }
        }
        if self.id().is_empty() {
            return false;
        }
        let filter = match id {
            "filter:all" => Filter::All,
            "filter:diff" => Filter::Diff,
            "filter:newer" => Filter::Newer,
            _ => return false,
        };
        self.filters.filter = filter;
        self.local.scroll = 0;
        self.remote.scroll = 0;
        self.comparison();
        true
    }

    pub(super) fn comparison(&mut self) -> Comparison {
        let filter = self.filters.filter;
        let mut local = vec![Status::Unknown; self.local.items.len()];
        let mut remote = vec![Status::Unknown; self.remote.items.len()];
        if self.two && self.local.ready && !self.local.path.is_empty() && self.remote.ready {
            // A missing name on an incomplete page is not proof of absence.
            if self.remote.total <= remote.len() {
                local.fill(Status::Only);
            }
            if self.local.total <= local.len() {
                remote.fill(Status::Only);
            }
            let by_name: HashMap<_, _> = self
                .local
                .items
                .iter()
                .enumerate()
                .map(|(i, v)| (name(v), i))
                .collect();
            for (i, v) in self.remote.items.iter().enumerate() {
                if let Some(&j) = by_name.get(name(v)) {
                    let state = compare_files(&self.local.items[j], v);
                    remote[i] = state;
                    local[j] = state;
                }
            }
        } else {
            // Host hints describe the linked folder, not a different folder picked later.
            for (s, v) in remote.iter_mut().zip(&self.remote.items) {
                *s = match text(v, "here") {
                    "olderHere" if !folder(v) => Status::RemoteNewer,
                    "notHere" => Status::Only,
                    "different" | "someOfIt" => Status::Different,
                    "same" => Status::Same,
                    "folderHere" => Status::Folder,
                    _ => Status::Unknown,
                };
            }
        }
        let count = |f| remote.iter().filter(|s| s.matches(f)).count();
        Comparison {
            filter,
            diff: format!("Diff only ({})", count(Filter::Diff)),
            newer: format!("Newer on server ({})", count(Filter::Newer)),
            local: visible(&mut self.local, &local, filter, true),
            remote: visible(&mut self.remote, &remote, filter, false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_uses_instants_and_slack_and_drops_hidden_selections() {
        let mut s = Sites::default();
        s.site = json!({"id":"fixture"});
        s.two = true;
        s.local.ready = true;
        s.local.path = "/fixture".into();
        s.remote.ready = true;
        for file in ["same", "newer", "unknown"] {
            s.local.items.push(json!({
                "name":file,"modified":"2026-12-15T06:00:00+03:00","size":55
            }));
        }
        s.remote.items = vec![
            json!({"name":"unknown","size":72}),
            json!({"name":"same","size":55,"modified":"2026-12-15T03:00:02Z"}),
            json!({"name":"newer","size":55,"modified":"2026-12-15T03:00:03Z"}),
        ];
        s.local.total = 3;
        s.remote.total = 3;
        s.remote.picked.extend([0, 1, 2]);
        s.local.picked.extend([0, 1, 2]);
        s.filter_action("filter:diff");
        assert_eq!(s.comparison().remote, [(0, "Different"), (2, "Newer")]);
        s.filter_action("filter:newer");
        let cmp = s.comparison();
        assert_eq!(cmp.local, [(1, "Older here")]);
        assert_eq!(cmp.remote, [(2, "Newer")]);
        for pane in [&s.local, &s.remote] {
            let selected = pane.selection();
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[0]["name"], "newer");
        }
    }

    #[test]
    fn partial_listings_do_not_prove_a_file_is_missing() {
        let mut s = Sites::default();
        s.two = true;
        s.local.path = "/fixture".into();
        s.local.ready = true;
        s.remote.ready = true;
        s.local.items.push(json!({"name":"a"}));
        s.remote.items.push(json!({"name":"b","here":"olderHere"}));
        s.local.total = 2;
        s.remote.total = 2;
        s.filters.filter = Filter::Diff;
        let cmp = s.comparison();
        assert!(cmp.local.is_empty() && cmp.remote.is_empty());
        s.local.total = 1;
        s.remote.total = 1;
        let cmp = s.comparison();
        assert_eq!(cmp.local, [(0, "Local only")]);
        assert_eq!(cmp.remote, [(0, "Not on PC")]);
        s.two = false;
        assert_eq!(s.comparison().remote, [(0, "Newer")]);
    }
}

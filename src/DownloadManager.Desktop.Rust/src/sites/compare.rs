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

#[derive(Default, Clone, Copy, PartialEq, Eq)]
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
    pullable: Vec<bool>,
}

impl Comparison {
    // Intersect with the final navigation rows, including the filename filter.
    pub(super) fn pull_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.remote
            .iter()
            .filter_map(|&(i, _)| self.pullable.get(i).copied().unwrap_or(false).then_some(i))
    }

    pub(super) fn buttons(&self) -> [(&str, &str, bool); 3] {
        [
            ("filter:all", "All items", self.filter == Filter::All),
            ("filter:diff", &self.diff, self.filter == Filter::Diff),
            ("filter:newer", &self.newer, self.filter == Filter::Newer),
        ]
    }
}

fn visible(pane: &mut Pane, statuses: &[Status], filter: Filter, local: bool, prune: bool) -> Rows {
    // A new listing can change the comparison on the opposite side too.
    if prune {
        pane.picked
            .retain(|&i| statuses.get(i).is_some_and(|s| s.matches(filter)));
    }
    statuses
        .iter()
        .enumerate()
        .filter(|(i, s)| s.matches(filter) || (!prune && pane.picked.contains(i)))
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

    pub(super) fn pull_newer(&mut self) {
        let picked: BTreeSet<_> = self.navigation_rows().pull_indices().collect();
        if picked.is_empty() {
            return;
        }
        // The normal review snapshots both the request and the conflict pairs.
        let previous = std::mem::replace(&mut self.remote.picked, picked);
        self.prepare_transfer("download");
        self.remote.picked = previous;
    }

    pub(super) fn comparison(&mut self) -> Comparison {
        let filter = self.filters.filter;
        let mut local = vec![Status::Unknown; self.local.items.len()];
        let mut remote = vec![Status::Unknown; self.remote.items.len()];
        let mut pullable = Vec::new();
        let ready = self.listing_ready();
        let roots =
            self.two && !self.has_second() && self.local.ready && self.local.path.is_empty();
        let paired = self.two && self.local.ready && !self.local.path.is_empty() && ready;
        if paired {
            // A missing name on an incomplete page is not proof of absence.
            if self.remote.total <= remote.len() {
                local.fill(Status::Only);
            }
            if self.local.total <= local.len() {
                remote.fill(Status::Only);
            }
            // Folder contents are not compared by a single directory listing.
            for (state, item) in local
                .iter_mut()
                .zip(&self.local.items)
                .chain(remote.iter_mut().zip(&self.remote.items))
            {
                if folder(item) {
                    *state = Status::Folder;
                }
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
            // Only actual pane matches qualify, never linked-folder Host hints.
            if !self.has_second() && (!self.managed() || has(&self.hello, "folders")) {
                pullable = remote
                    .iter()
                    .zip(&self.remote.items)
                    .map(|(&state, v)| state == Status::RemoteNewer && leaf(name(v)))
                    .collect();
            }
        } else if !self.two && ready {
            // Host hints describe the linked folder, not a different folder picked later.
            for (s, v) in remote.iter_mut().zip(&self.remote.items) {
                *s = match text(v, "here") {
                    "olderHere" if !folder(v) => Status::RemoteNewer,
                    "notHere" => Status::Only,
                    "olderHere" | "different" | "someOfIt" => Status::Different,
                    "same" => Status::Same,
                    "folderHere" => Status::Folder,
                    _ => Status::Unknown,
                };
            }
        }
        let left = if roots { Filter::All } else { filter };
        let count = |f| remote.iter().filter(|s| s.matches(f)).count();
        Comparison {
            filter,
            pullable,
            diff: format!("Diff only ({})", count(Filter::Diff)),
            newer: format!("Newer on server ({})", count(Filter::Newer)),
            local: visible(&mut self.local, &local, left, true, paired || roots),
            remote: visible(
                &mut self.remote,
                &remote,
                filter,
                false,
                paired || !self.two && ready,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_uses_instants_and_slack_and_drops_hidden_selections() {
        let mut s = Sites {
            site: json!({"id":"fixture"}),
            two: true,
            ..Default::default()
        };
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
    fn pull_reviews_only_newer_matches_without_replacing_selection_or_starting_sync() {
        let mut s = Sites {
            visible: true,
            two: true,
            hello: json!({"capabilities":["sites"]}),
            site: json!({"id":"fixture"}),
            ..Default::default()
        };
        s.local.ready = true;
        s.local.path = "/fixture".into();
        s.remote.ready = true;
        s.remote.path = "/pub".into();
        for file in ["first", "second", "folder", "close", "unknown", "Case"] {
            s.local.items.push(json!({
                "name":file,"modified":"2026-12-15T01:00:00Z"
            }));
        }
        for file in ["missing", "second", "folder", "case", "first"] {
            s.remote.items.push(json!({
                "name":file,"modified":"2026-12-15T01:00:03Z","here":"olderHere"
            }));
        }
        s.remote.items[2]["isFolder"] = json!(true);
        s.remote
            .items
            .push(json!({"name":"close","modified":"2026-12-15T01:00:02Z"}));
        s.remote.items.push(json!({"name":"unknown","size":90}));
        s.remote.picked.insert(0);
        assert_eq!(s.navigation_rows().pull_indices().count(), 2);
        assert!(s.action("sites.pullNewer").is_none());
        assert!(s.dialog == Dialog::Conflict);
        let review = s.conflict.as_ref().unwrap();
        assert_eq!(review.request["direction"], "download");
        assert_eq!(review.request["localFolder"], "/fixture");
        assert_eq!(
            review.request["names"],
            json!([{"name":"second","isFolder":false},{"name":"first","isFolder":false}])
        );
        assert_eq!(review.pairs.len(), 2);
        assert_eq!(review.choice, "skip");
        assert!(!review.all);
        assert_eq!(s.remote.picked, BTreeSet::from([0]));
        assert!(s.action("sites.cancel").is_none());
        s.local.ready = false;
        assert!(s.action("sites.pullNewer").is_none());
        assert!(s.dialog == Dialog::None);
        s.local.ready = true;
        s.second.site = json!({"id":"other"});
        assert_eq!(s.navigation_rows().pull_indices().count(), 0);
        s.second.site = Value::Null;
        assert!(s.action("sites.sync").is_none());
        assert!(s.dialog == Dialog::Sync);
    }

    #[test]
    fn partial_listings_do_not_prove_a_file_is_missing() {
        let mut s = Sites {
            two: true,
            ..Default::default()
        };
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

//! The host begins and ends each tree. Use the same clipped logical rectangles and
//! stable action keys as pointer dispatch, including after a sort or modal change.
use crate::{
    filters::TORRENT_VIEWS,
    list::{COLUMNS, List},
};
use mdshared_ui::{
    a11y::{
        self, Tree,
        accesskit::{Live, Node, NodeId, Role},
        id,
    },
    gfx::Rect,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

type Hit = (Rect, String);

#[derive(Default)]
pub struct View<'a> {
    pub sites: &'a [Value],
    pub options: Option<&'a crate::options::Options>,
    pub links: Option<Rect>,
    pub intake: Option<&'a crate::intake::Intake>,
    pub inspector_tab: usize,
    pub search_enabled: bool,
    pub palette_query: Option<Rect>,
}

/// Keep one per window; reset when switching hosts. Only fixed phrases and
/// counts reach UIA. In particular, never interpolate a server error or job ID.
#[derive(Default)]
pub struct Announcements {
    states: Option<HashMap<String, &'static str>>,
    disconnected: bool,
    notice: Option<u64>,
    error_pending: bool,
    message: String,
    urgent: bool,
    alternate: bool,
}

fn status(job: &Value) -> &'static str {
    match job["state"].as_str() {
        Some("queued") => "queued",
        Some("connecting") => "connecting",
        Some("downloading") => "in progress",
        Some("retryWaiting") => "waiting to retry",
        Some("verifying") => "verifying",
        Some("paused") if job["failure"]["kind"] == "diskFull" => "paused, disk full",
        Some("paused") => "paused",
        Some("completed") => "completed",
        Some("failed") => "failed",
        Some("cancelled") => "cancelled",
        _ => "updated",
    }
}

impl Announcements {
    /// Signal a command or validation failure once at the point of failure.
    pub fn error(&mut self) {
        self.error_pending = true;
    }

    /// Call after `build` on every accessibility frame with the full snapshot,
    /// not the visible rows. The first online snapshot establishes a baseline.
    pub fn attach(
        &mut self,
        tree: &mut Tree,
        jobs: &[Value],
        online: bool,
        disconnected: bool,
        notice: &str,
    ) {
        let mut parts = Vec::new();
        let mut urgent = false;
        if disconnected && !self.disconnected {
            parts.push("Host disconnected.".into());
            urgent = true;
        } else if online && self.disconnected {
            parts.push("Host reconnected.".into());
        }
        self.disconnected = disconnected || (self.disconnected && !online);
        let fingerprint = (!notice.is_empty()).then(|| {
            let mut hash = DefaultHasher::new();
            notice.hash(&mut hash);
            hash.finish()
        });
        if std::mem::take(&mut self.error_pending) {
            parts.push("Action failed. Review the error.".into());
            urgent = true;
        } else if fingerprint.is_some() && fingerprint != self.notice {
            parts.push("New message. Review the notification.".into());
        }
        self.notice = fingerprint;

        if online && !disconnected {
            let mut changes = std::collections::BTreeMap::new();
            let mut next = HashMap::with_capacity(jobs.len());
            for job in jobs {
                let Some(key) = job["id"].as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                let state = status(job);
                let previous = self.states.as_mut().and_then(|map| map.remove_entry(key));
                if self.states.is_some() && previous.as_ref().map(|(_, s)| *s) != Some(state) {
                    *changes.entry(state).or_insert(0usize) += 1;
                    urgent |= matches!(state, "failed" | "paused, disk full");
                }
                next.insert(previous.map_or_else(|| key.to_owned(), |(k, _)| k), state);
            }
            self.states = Some(next);
            for (state, count) in changes {
                let noun = if count == 1 { "download" } else { "downloads" };
                parts.push(format!("{count} {noun} {state}."));
            }
        }

        if !parts.is_empty() {
            let message = parts.join(" ");
            // Two separate failures can have identical safe text. Only then
            // replace the node so UIA sees a fresh event, even on adjacent frames.
            if message == self.message {
                self.alternate = !self.alternate;
            }
            self.message = message;
            self.urgent = urgent;
        }
        if self.message.is_empty() {
            return;
        }
        let author = if self.alternate { "live.alt" } else { "live" };
        let mut node = a11y::live_text(&self.message, author, Rect::default());
        if self.urgent {
            node.set_live(Live::Assertive);
        }
        let root = tree.root();
        if let Some(window) = tree.get_mut(root) {
            window.push_child(id(author));
            tree.add(id(author), node);
        }
    }
}

// Keep the footer button when a confirmation has a second, title-bar Cancel hit.
// Pointer-only surfaces cannot be invoked through the accessibility dispatcher.
fn targets(hits: &[Hit]) -> impl Iterator<Item = (Rect, &str)> {
    let cancel = hits.iter().rposition(|(_, k)| k == "cancel");
    hits.iter().enumerate().filter_map(move |(i, (r, k))| {
        (!k.is_empty()
            && k != "overlay:backdrop"
            && k != "noop"
            && !matches!(
                k.as_str(),
                "inspector.priority.dismiss"
                    | "inspector.priority.menu"
                    | "list:blank"
                    | "list:header"
                    | "list:empty"
            )
            && !k.starts_with("list:thumb-")
            && !k.starts_with("list:resize:")
            && (k != "cancel" || Some(i) == cancel))
            .then_some((*r, k.as_str()))
    })
}

/// Resolve only against current hits, never an index cached from an older frame.
pub fn action(hits: &[Hit], node: NodeId) -> Option<String> {
    targets(hits)
        .find(|(_, key)| *key != "search" && id(key) == node)
        .map(|(_, key)| key.to_owned())
}

fn name(key: &str, list: &List, sites: &[Value], toolbar_bulk: bool) -> String {
    if key == "queueMenu" {
        return "Queue controls and scheduler".into();
    }
    let (prefix, arg) = key.split_once(':').unwrap_or((key, ""));
    if matches!(prefix, "queueStart" | "queueStop") {
        let verb = if prefix == "queueStart" {
            "Start"
        } else {
            "Stop"
        };
        return format!(
            "{verb} queue {}",
            arg.split_once(':').map_or("", |(_, label)| label)
        );
    }
    if matches!(prefix, "nav" | "chip" | "fold") {
        let label = match arg {
            "all" => "All downloads",
            "unf" => "Unfinished",
            "unf:active" => "Active",
            "unf:queued" => "Queued",
            "unf:failed" => "Failed",
            "attention" => "Needs attention",
            "completed" => "Completed",
            "extractions" => "Extractions",
            "pwd" => "Needs password",
            "tor" => "Torrents",
            "torbox" => "My TorBox",
            "waitTB" | "waiting" => "Waiting for TorBox",
            "fromTB" => "From TorBox",
            "sites-home" => "All remotes",
            "sites-transfers" => "Transfers",
            "queues" => "Queues",
            "cat" => "Categories",
            arg if arg.starts_with("queue:") => {
                let queue_id = arg.split(':').nth(1).and_then(|s| s.parse().ok());
                queue_id
                    .and_then(|id| list.queue_names.get(&id))
                    .map_or("Queue", String::as_str)
            }
            arg if arg.starts_with("remote:") => sites
                .iter()
                .find(|site| site["id"].as_str() == arg.strip_prefix("remote:"))
                .and_then(|site| site["name"].as_str())
                .filter(|name| !name.is_empty())
                .unwrap_or("Remote"),
            arg if arg.starts_with("tor:") => TORRENT_VIEWS
                .iter()
                .find(|(id, _)| *id == arg)
                .map_or("Torrents", |(_, label)| *label),
            _ => arg.split_once(':').map_or(arg, |(_, s)| s),
        };
        return if prefix == "fold" {
            format!("Toggle {label}")
        } else {
            label.into()
        };
    }
    if prefix == "sort" || prefix == "column" {
        if arg == "reset" {
            return "Reset columns".into();
        }
        let column = COLUMNS
            .iter()
            .find(|c| c.key == arg)
            .map_or(arg, |c| c.label);
        return if prefix == "sort" {
            format!("Sort by {column}")
        } else {
            column.into()
        };
    }
    if let Some(i) = key
        .strip_prefix("add.row.")
        .and_then(|s| s.parse::<usize>().ok())
    {
        return format!("Include link {}", i.saturating_add(1));
    }
    match prefix {
        "menu" => "Main menu",
        "theme" => "Toggle dark or light mode",
        "palette" => "Command palette (Ctrl+K)",
        "add" => "Smart Add (Ctrl+N)",
        "torbox" => "My TorBox",
        "limit" => "Download speed limit",
        "browser-ext" => "Get the browser extension",
        "browser.dismiss" => "Dismiss browser extension message",
        "whats-new" => "What's new",
        "container-import" => "Import link container",
        "import-list" => "Import download list",
        "export-list" => "Export download list",
        "delete-completed" => "Delete completed downloads",
        "stop-all" => "Stop all downloads",
        "sites-add" => "Add a remote",
        "sites.bulk" => match arg {
            "pause" if toolbar_bulk => "Pause transfers",
            "resume" if toolbar_bulk => "Resume transfers",
            "pause" => "Pause all",
            "resume" => "Resume all",
            "retry" => "Retry all",
            "clear" => "Clear done",
            _ => "Transfer action",
        },
        "quick" => match arg.split(':').next().unwrap_or_default() {
            "pause" => "Pause download",
            "resume" => "Resume download",
            "queue" => "Queue details",
            "float" => "Pop out progress",
            "folder" => "Show folder",
            "password" => "Enter archive password",
            "refreshUrl" => "Refresh URL",
            _ => "Download action",
        },
        "columns" => "Choose columns",
        "strip.remove" => "Remove selected completed downloads from the list and keep files",
        "inspector" => "Toggle Inspector",
        "speed" => "Toggle speed graph",
        "rail.toggle" => "Toggle sidebar",
        "dismiss" => "Dismiss message",
        "change.undo" => "Undo last change",
        "change.dismiss" => "Dismiss message and cancel any pending removal",
        "downloadNext" => "Download next",
        "window.min" => "Minimize",
        "window.max" => "Maximize or restore",
        "window.close" => "Close window",
        "list" => return format!("Scroll {arg}"),
        "inspector.close" => "Close Inspector",
        "inspector.popout" => "Expand or restore Inspector",
        "inspector.folder" => "Open folder",
        "inspector.queue" => "View queue",
        "inspector.float" => "Pop out progress",
        "inspector.magnet" => "Copy magnet link",
        "inspector.recheck" => "Force recheck",
        "inspector.announce" => "Announce now",
        "inspector.file" => "Package file",
        "inspector.wanted" => "Download file",
        "inspector.priority" => "File priority",
        "inspector.priority.high" => "High",
        "inspector.priority.normal" => "Normal",
        "inspector.priority.low" => "Low",
        "inspector.priority.skip" => "Skip",
        "password" => "Enter password",
        "refreshUrl" | "inspector.refreshUrl" => "Refresh URL",
        "confirm.toggleFiles" => "Also delete files from disk",
        "confirm.remove" => "Remove from list",
        "confirm.deleteFiles" => "Delete files and remove from list",
        "confirm.cancelJob" => "Cancel download",
        "confirm.cancelPackage" => "Cancel package",
        "confirm.discardOptions" => "Discard",
        "add.start" => "Start now",
        "add.later" => "Queue for later",
        "add.check" => "Check link",
        "add.browse" => "Browse for destination folder",
        "add.auth" => "Use HTTP Basic authentication",
        "add.skip" => "Skip URLs already in the list",
        "add.remember" => "Use this folder next time too",
        "add.package" => "Group links as a package",
        "add.policy" => "If a file exists",
        "add.prev" => "Previous links",
        "add.more" => "Next links",
        _ => {
            let mut words = String::new();
            for ch in prefix.rsplit('.').next().unwrap_or(prefix).chars() {
                if ch.is_uppercase() {
                    words.push(' ');
                }
                words.push(if words.is_empty() {
                    ch.to_ascii_uppercase()
                } else {
                    ch
                });
            }
            return words;
        }
    }
    .into()
}

fn search_input(label: &str, key: &str, bounds: Rect) -> Node {
    // Search text can contain private filenames or links. Advertise Value for
    // replacing the query, while keeping the committed text out of the tree.
    let mut node = a11y::text_input(label, key, bounds, "", false);
    node.set_role(Role::SearchInput);
    node
}

#[derive(Default)]
struct Group {
    children: Vec<NodeId>,
    bounds: Option<Rect>,
}
impl Group {
    fn push(&mut self, child: NodeId, r: Rect) {
        self.children.push(child);
        self.include(r);
    }

    fn include(&mut self, r: Rect) {
        self.bounds = Some(match self.bounds {
            None => r,
            Some(b) => {
                let x = b.x.min(r.x);
                let y = b.y.min(r.y);
                Rect::new(
                    x,
                    y,
                    b.right().max(r.right()) - x,
                    b.bottom().max(r.bottom()) - y,
                )
            }
        });
    }
}

pub fn build(
    tree: &mut Tree,
    scale: f32,
    hits: &[Hit],
    jobs: &[Value],
    list: &List,
    focused: &str,
    view: View<'_>,
) -> NodeId {
    let has = |key: &str| hits.iter().any(|(_, k)| k == key);
    let confirmation = if has("confirm.discardOptions") {
        Some(("discard.dialog", "Discard changes?", "Keep"))
    } else if has("confirm.cancelPackage") {
        Some((
            "cancel-package.dialog",
            "Cancel package?",
            "Keep downloading",
        ))
    } else if has("confirm.cancelJob") {
        Some(("cancel-download.dialog", "Cancel download?", "Keep it"))
    } else if has("confirm.toggleFiles") || has("confirm.deleteFiles") {
        Some(("delete.dialog", "Delete selected downloads?", "Cancel"))
    } else if has("confirm.remove") {
        Some((
            "delete.dialog",
            "Remove completed downloads from the list?",
            "Cancel",
        ))
    } else if hits.iter().filter(|(_, k)| k == "cancel").count() > 1 && has("overlay:backdrop") {
        Some(("delete.dialog", "Delete selected downloads?", "Cancel"))
    } else {
        None
    };
    let add = has("add.cancel");
    let popup = has("overlay:backdrop") && confirmation.is_none() && !add;
    let container = !popup
        && !add
        && confirmation.is_none()
        && view.intake.is_some_and(|s| s.container_visible())
        && hits.iter().any(|(_, k)| k.starts_with("intake."));
    let palette_query = view.palette_query.filter(|_| popup);
    let palette = palette_query.is_some();
    // The toolbar and the expanded drawer share the same bulk action keys.
    // Only the toolbar controls are above the drawer's header hit.
    let transfer_header = hits
        .iter()
        .find_map(|(r, k)| (k == "sites.transfers").then_some(r.y));
    let tabs: &[&str] = if has("inspector.tab:3") {
        &[
            "Overview", "Files", "Peers", "Trackers", "Pieces", "Options",
        ]
    } else if has("inspector.tab:2") {
        &["Overview", "Connections", "Limits & Done"]
    } else {
        &["Files", "Extraction"]
    };
    let mut rows = Group::default();
    let mut strip = Group::default();
    let mut content = Group::default();
    let mut window = Vec::new();
    let mut seen = HashSet::new();
    let mut focus = None;
    let mut row_focus = None;
    let mut by_id = None;
    for (r, key) in targets(hits) {
        if key == "search" && !view.search_enabled {
            continue;
        }
        let nid = id(key);
        if !seen.insert(nid) {
            continue;
        }
        let mut node = if let Some(job_id) = key.strip_prefix("row:") {
            let index = by_id.get_or_insert_with(|| {
                jobs.iter()
                    .filter_map(|j| Some((j["id"].as_str()?, j)))
                    .collect::<HashMap<_, _>>()
            });
            let job = index.get(job_id);
            let label = job
                .and_then(|j| j["fileName"].as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Download");
            let mut n = a11y::button(label, key, r, false);
            n.set_role(Role::ListBoxOption);
            n.set_position_in_set(rows.children.len());
            n.set_selected(list.selected.contains(job_id));
            if let Some(job) = job.filter(|j| j["state"].is_string()) {
                n.set_description(status(job));
            }
            if list.focus.as_deref() == Some(job_id) {
                row_focus = Some(nid);
            }
            rows.push(nid, r);
            n
        } else if let Some(i) = key
            .strip_prefix("inspector.tab:")
            .and_then(|s| s.parse::<usize>().ok())
        {
            strip.push(nid, r);
            a11y::tab(
                tabs.get(i).copied().unwrap_or("Inspector"),
                key,
                r,
                i == view.inspector_tab,
                i,
            )
        } else {
            let chrome = key.starts_with("window.");
            if chrome {
                window.push(nid);
            } else {
                content.push(nid, r);
            }
            let label = match confirmation {
                Some((_, _, safe)) if key == "cancel" => safe.into(),
                _ => view
                    .options
                    .and_then(|options| options.page_label(key))
                    .unwrap_or_else(|| {
                        name(
                            key,
                            list,
                            view.sites,
                            transfer_header.is_some_and(|top| r.bottom() <= top),
                        )
                    }),
            };
            if container
                && let Some((caption, checked)) = view.intake.and_then(|s| s.container_check(key))
            {
                a11y::check_box(&caption, key, r, checked, false)
            } else if key == "search" {
                search_input("Search downloads", key, r)
            } else if key == "confirm.toggleFiles" {
                a11y::check_box(&label, key, r, Some(has("confirm.deleteFiles")), false)
            } else if let Some(column) = key.strip_prefix("column:").filter(|s| *s != "reset") {
                a11y::check_box(&label, key, r, Some(list.visible(column)), false)
            } else if matches!(
                key,
                "add.auth" | "add.skip" | "add.remember" | "add.package" | "inspector.sequential"
            ) || key.starts_with("add.row.")
                || key.starts_with("inspector.wanted:")
                || key.starts_with("inspector.goal:")
            {
                a11y::check_box(&label, key, r, None, false)
            } else {
                let mut n = a11y::button(&label, key, r, false);
                if palette && !chrome {
                    n.set_role(Role::ListBoxOption);
                    n.set_position_in_set(content.children.len() - 1);
                    n.set_selected(false);
                } else if popup && !chrome {
                    n.set_role(Role::MenuItem);
                } else if let Some(column) = key.strip_prefix("sort:") {
                    a11y::set_sort(
                        &mut n,
                        (list.sort == Some(column)).then_some(list.descending),
                    );
                }
                n
            }
        };
        if key == focused {
            focus = Some(nid);
        }
        if key == "palette" {
            node.set_keyboard_shortcut("Ctrl+K");
        }
        tree.add(nid, node);
    }
    if let Some(r) = rows.bounds {
        let mut n = a11y::group("Downloads", "downloads", r, rows.children);
        n.set_role(Role::ListBox);
        n.set_multiselectable();
        n.set_size_of_set(n.children().len());
        tree.add(id("downloads"), n);
        content.push(id("downloads"), r);
    }
    if let Some(r) = strip.bounds {
        tree.add(
            id("inspector.tabs"),
            a11y::tab_list("Inspector", "inspector.tabs", r, strip.children),
        );
        content.push(id("inspector.tabs"), r);
    }
    let root = tree.root();
    let mut keyboard = focus.or(row_focus).unwrap_or(root);
    if confirmation.is_some() || add || popup || container {
        let (author, title) = if let Some((author, title, _)) = confirmation {
            (author, title)
        } else if container {
            ("container.dialog", "Import Link Container")
        } else if add {
            ("add.dialog", "Smart Add")
        } else if palette {
            ("palette.dialog", "Command palette")
        } else {
            ("menu.popup", "Menu")
        };
        if confirmation.is_some() {
            keyboard = if focused == "cancel" || focused.starts_with("confirm.") {
                focus
            } else {
                None
            }
            .or_else(|| has("cancel").then(|| id("cancel")))
            .unwrap_or(id(author));
        } else if palette || add {
            // Editors handle input directly rather than through pointer actions.
            // Keep their contents (including private URLs) out of the tree.
            let (field, mut input) = if let Some(bounds) = palette_query {
                let field = "palette.query";
                (field, search_input("Search commands", field, bounds))
            } else {
                let mut input = if let Some(bounds) = view.links {
                    content.include(bounds);
                    a11y::text_input("URLs and numbered ranges", "add.links", bounds, "", false)
                } else {
                    Node::new(Role::MultilineTextInput)
                };
                input.set_role(Role::MultilineTextInput);
                input.set_label("URLs and numbered ranges");
                input.set_author_id("add.links");
                ("add.links", input)
            };
            if palette {
                input.set_controls(vec![id("palette.results")]);
                let mut results = a11y::group(
                    "Commands",
                    "palette.results",
                    content.bounds.unwrap_or_default(),
                    content.children,
                );
                results.set_role(Role::ListBox);
                results.set_size_of_set(results.children().len());
                if let Some(&active) = results
                    .children()
                    .iter()
                    .find(|&&n| Some(n) == focus)
                    .or_else(|| results.children().first())
                {
                    input.set_active_descendant(active);
                }
                tree.add(id("palette.results"), results);
                content.children = vec![id("palette.results")];
            }
            tree.add(id(field), input);
            content.children.insert(0, id(field));
            if palette || focus.is_none() {
                keyboard = id(field);
            }
        } else if focus.is_none() {
            keyboard = content.children.first().copied().unwrap_or(id(author));
        }
        if let Some(rect) = palette_query {
            content.include(rect);
        }
        let r = content.bounds.unwrap_or_default();
        let mut dialog = a11y::dialog(title, author, r, true, content.children);
        if popup && !palette {
            dialog.set_role(Role::Menu);
        }
        tree.add(id(author), dialog);
        window.push(id(author));
    } else {
        window.extend(content.children);
    }
    tree.add(
        root,
        a11y::window("Inbound Download Manager", scale, window),
    );
    keyboard
}

#[cfg(test)]
mod tests {
    use super::*;
    use mdshared_ui::a11y::accesskit::Toggled;
    use serde_json::json;

    fn hits(keys: &[&str]) -> Vec<Hit> {
        keys.iter()
            .enumerate()
            .map(|(i, k)| (Rect::new(10., i as f32 * 30., 180., 30.), (*k).into()))
            .collect()
    }

    fn frame(
        live: &mut Announcements,
        tree: &mut Tree,
        jobs: &[Value],
        online: bool,
        notice: &str,
    ) -> Vec<(Live, String)> {
        tree.begin();
        let focus = build(tree, 1., &[], jobs, &List::default(), "", View::default());
        live.attach(tree, jobs, online, !online, notice);
        tree.end(focus)
            .nodes
            .into_iter()
            .filter_map(|(_, n)| Some((n.live()?, n.value()?.to_owned())))
            .collect()
    }

    #[test]
    fn live_updates_ignore_ticks_and_order_but_report_distinct_failures() {
        let mut tree = Tree::new(id("root"));
        let mut live = Announcements::default();
        let mut jobs = [
            json!({"id":"private","state":"downloading","fileName":"private.zip"}),
            json!({"id":"second","state":"queued"}),
        ];
        assert!(frame(&mut live, &mut tree, &jobs, true, "").is_empty());
        jobs.reverse();
        jobs[1]["receivedBytes"] = json!(8192);
        assert!(frame(&mut live, &mut tree, &jobs, true, "").is_empty());
        for i in [0, 1] {
            jobs[i]["state"] = json!("failed");
            jobs[i]["failure"] = json!({"message":"secret URL"});
            assert_eq!(
                frame(&mut live, &mut tree, &jobs, true, ""),
                [(Live::Assertive, "1 download failed.".into())]
            );
            assert!(frame(&mut live, &mut tree, &jobs, true, "").is_empty());
        }
        for job in &mut jobs {
            job["state"] = json!("completed");
        }
        assert_eq!(
            frame(&mut live, &mut tree, &jobs, true, ""),
            [(Live::Polite, "2 downloads completed.".into())]
        );
    }

    #[test]
    fn errors_are_generic_and_disconnect_is_edge_triggered() {
        let mut tree = Tree::new(id("root"));
        let mut live = Announcements::default();
        let secret = "https://example.invalid/?token=private";
        live.error();
        assert_eq!(
            frame(&mut live, &mut tree, &[], true, secret),
            [(Live::Assertive, "Action failed. Review the error.".into())]
        );
        assert!(frame(&mut live, &mut tree, &[], true, secret).is_empty());
        assert_eq!(
            frame(&mut live, &mut tree, &[], false, secret),
            [(Live::Assertive, "Host disconnected.".into())]
        );
        assert!(frame(&mut live, &mut tree, &[], false, secret).is_empty());
        assert_eq!(
            frame(&mut live, &mut tree, &[], true, ""),
            [(Live::Polite, "Host reconnected.".into())]
        );
    }

    #[test]
    fn row_identity_selection_and_focus_follow_job_not_sort_position() {
        let mut tree = Tree::new(id("root"));
        let jobs = [
            json!({"id":"a","fileName":"a.zip"}),
            json!({"id":"b","fileName":"b.zip","state":"paused"}),
        ];
        let mut list = List::default();
        list.activate("row:b", &jobs, false, false);
        for keys in [["row:a", "row:b"], ["row:b", "row:a"]] {
            let hits = hits(&keys);
            tree.begin();
            let focus = build(&mut tree, 1.5, &hits, &jobs, &list, "", View::default());
            assert_eq!(focus, id("row:b"));
            assert_eq!(action(&hits, focus).as_deref(), Some("row:b"));
            let row = tree.get_mut(focus).unwrap();
            assert_eq!(row.role(), Role::ListBoxOption);
            assert_eq!(row.label(), Some("b.zip"));
            assert_eq!(row.is_selected(), Some(true));
            assert_eq!(
                row.bounds(),
                Some(a11y::bounds(
                    hits.iter().find(|h| h.1 == "row:b").unwrap().0
                ))
            );
            tree.end(focus);
        }
    }

    #[test]
    fn options_buttons_use_the_visible_local_and_managed_page_names() {
        let mut options = crate::options::Options::default();
        let mut tree = Tree::new(id("root"));
        for (managed, titles) in [
            (
                false,
                &[
                    "General",
                    "Save to",
                    "Downloads",
                    "Connection",
                    "Proxy",
                    "Site logins",
                    "Updates",
                    "Sounds",
                    "TorBox account",
                    "Torrents",
                    "Extraction",
                    "Web UI",
                    "Remote files",
                ][..],
            ),
            (
                true,
                &[
                    "This PC",
                    "Sounds on this PC",
                    "Office",
                    "TorBox account (Office)",
                    "Extraction (Office)",
                    "Web UI on this PC",
                    "Remote files on this PC",
                ][..],
            ),
        ] {
            options.open(
                &serde_json::json!({"serverName":"Office"}),
                &Value::Null,
                managed,
            );
            let buttons: Vec<_> = (0..titles.len())
                .map(|i| {
                    (
                        Rect::new(0., i as f32 * 28., 150., 28.),
                        format!("options.page:{i}"),
                    )
                })
                .collect();
            tree.begin();
            let focus = build(
                &mut tree,
                1.,
                &buttons,
                &[],
                &List::default(),
                "",
                View {
                    options: Some(&options),
                    ..Default::default()
                },
            );
            for ((_, key), title) in buttons.iter().zip(titles) {
                assert_eq!(tree.get_mut(id(key)).unwrap().label(), Some(*title));
            }
            tree.end(focus);
        }
    }

    #[test]
    fn inspector_and_palette_have_distinct_focus_and_actions() {
        let mut tree = Tree::new(id("root"));
        let list = List::default();
        let main = hits(&[
            "palette",
            "inspector.tab:0",
            "inspector.tab:1",
            "inspector.tab:2",
        ]);
        tree.begin();
        let view = View {
            inspector_tab: 1,
            ..Default::default()
        };
        let focus = build(&mut tree, 1., &main, &[], &list, "inspector.tab:1", view);
        let tab = tree.get_mut(focus).unwrap();
        assert_eq!(tab.role(), Role::Tab);
        assert_eq!(tab.label(), Some("Connections"));
        assert_eq!(tab.is_selected(), Some(true));
        tree.end(focus);
        tree.begin();
        let popup = hits(&["overlay:backdrop", "overlay:backdrop", "add", "columns"]);
        let view = View {
            palette_query: Some(Rect::new(20., 50., 400., 45.)),
            ..Default::default()
        };
        let query = build(&mut tree, 1., &popup, &[], &list, "columns", view);
        assert_eq!(tree.get_mut(query).unwrap().role(), Role::SearchInput);
        assert_eq!(
            tree.get_mut(query).unwrap().active_descendant(),
            Some(id("columns"))
        );
        tree.end(query);
        assert!(!tree.accepts(focus));
        assert_eq!(action(&popup, focus), None);
        assert_eq!(action(&popup, id("columns")).as_deref(), Some("columns"));
    }

    #[test]
    fn empty_palette_keeps_focus_and_window_buttons_outside_results() {
        let mut tree = Tree::new(id("root"));
        tree.begin();
        let popup = hits(&["overlay:backdrop", "overlay:backdrop", "window.close"]);
        let view = View {
            palette_query: Some(Rect::new(20., 50., 400., 45.)),
            ..Default::default()
        };
        let query = build(
            &mut tree,
            1.,
            &popup,
            &[],
            &List::default(),
            "palette",
            view,
        );
        assert_eq!(query, id("palette.query"));
        assert_eq!(
            tree.get_mut(id("window.close")).unwrap().role(),
            Role::Button
        );
        assert!(
            tree.get_mut(id("palette.results"))
                .unwrap()
                .children()
                .is_empty()
        );
        tree.end(query);
    }

    #[test]
    fn smart_add_never_uses_a_submit_button_as_default_focus() {
        let mut tree = Tree::new(id("root"));
        tree.begin();
        let form = hits(&["add.skip", "add.start", "add.cancel"]);
        let focus = build(
            &mut tree,
            1.,
            &form,
            &[],
            &List::default(),
            "add",
            View {
                links: Some(Rect::new(50., 80., 400., 80.)),
                ..Default::default()
            },
        );
        assert_eq!(
            tree.get_mut(focus).unwrap().bounds(),
            Some(a11y::bounds(Rect::new(50., 80., 400., 80.)))
        );
        assert!(
            tree.get_mut(focus)
                .unwrap()
                .supports_action(a11y::accesskit::Action::SetValue)
        );
        assert_eq!(
            tree.get_mut(focus).unwrap().role(),
            Role::MultilineTextInput
        );
        assert_eq!(tree.get_mut(id("add.skip")).unwrap().role(), Role::CheckBox);
        assert!(tree.get_mut(id("add.dialog")).unwrap().is_modal());
        tree.end(focus);
        assert_eq!(action(&form, focus), None);
    }

    #[test]
    fn delete_focus_and_bounds_use_footer_cancel_and_reject_stale_primary() {
        let mut tree = Tree::new(id("root"));
        for (primary, checked) in [
            ("confirm.remove", Toggled::False),
            ("confirm.deleteFiles", Toggled::True),
        ] {
            let dialog = hits(&["cancel", "cancel", "confirm.toggleFiles", primary, "cancel"]);
            tree.begin();
            let focus = build(
                &mut tree,
                1.,
                &dialog,
                &[],
                &List::default(),
                "delete",
                View::default(),
            );
            assert_eq!(focus, id("cancel"));
            assert_eq!(
                tree.get_mut(focus).unwrap().bounds(),
                Some(a11y::bounds(dialog[4].0))
            );
            assert_eq!(
                tree.get_mut(id("confirm.toggleFiles")).unwrap().toggled(),
                Some(checked)
            );
            tree.end(focus);
            assert_eq!(action(&dialog, focus).as_deref(), Some("cancel"));
            assert_eq!(
                action(&dialog, id("confirm.deleteFiles")).is_some(),
                primary == "confirm.deleteFiles"
            );
        }
    }
}

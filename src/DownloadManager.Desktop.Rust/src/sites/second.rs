//! The left grid shares scrolling and comparison with the Host folder grid.
//! While a remote owns it, park the Host folder and never dispatch local actions.
use super::*;

#[derive(Default)]
pub(super) struct Second {
    pub site: Value,
    host: Pane,
}

impl Sites {
    pub(super) fn has_second(&self) -> bool {
        !text(&self.second.site, "id").is_empty()
    }

    pub(super) fn remote_side(&self, left: bool) -> Option<(&Value, &Pane)> {
        if self.id().is_empty() {
            return None;
        }
        if !left {
            return Some((&self.site, &self.remote));
        }
        let site = &self.second.site;
        (self.two
            && self.has_second()
            && has(&self.hello, "sitesRemoteCopy")
            && self
                .sites
                .iter()
                .any(|v| v["id"] == site["id"] && identity(v) == identity(site)))
        .then_some((site, &self.local))
    }

    fn left_paths(&self) -> Option<String> {
        let (_, pane) = self.remote_side(true)?;
        if !pane.ready
            || !pane.path.starts_with('/')
            || pane.path.contains(['\\', '\0', '\r', '\n'])
            || pane.path.split('/').any(|part| matches!(part, "." | ".."))
        {
            return None;
        }
        if pane.picked.is_empty() {
            return Some(pane.path.clone());
        }
        let mut paths = Vec::new();
        for &i in &pane.picked {
            let n = name(pane.items.get(i)?);
            if !leaf(n) || n.contains(['\r', '\n']) {
                return None;
            }
            paths.push(join(&pane.path, n));
        }
        Some(paths.join("\n"))
    }

    pub(super) fn can_copy_left_path(&self) -> bool {
        !self.modal()
            && self.pending.is_none()
            && self.queue.is_empty()
            && self.left_paths().is_some()
    }

    fn restore_host(&mut self) {
        if self.has_second() {
            self.reset_grid_focus();
            self.local = std::mem::take(&mut self.second).host;
            self.two = self.local_allowed() || has(&self.hello, "folders");
        }
    }

    pub(super) fn update_second(&mut self, sites: &[Value]) {
        // A changed destination must also stop unsent batches after the first
        // policy group has left the review dialog.
        self.queue.retain(|(_, b)| {
            b["direction"] != "between"
                || ["siteId", "targetSiteId"].iter().all(|&key| {
                    let before = self.sites.iter().find(|v| v["id"] == b[key]);
                    before.is_some_and(|old| {
                        sites.iter().any(|v| {
                            identity(v) == identity(old)
                                && (key != "targetSiteId" || v["readOnly"] != true)
                        })
                    })
                })
        });
        if !self.has_second() {
            return;
        }
        if let Some(site) = sites.iter().find(|v| v["id"] == self.second.site["id"])
            && identity(site) == identity(&self.second.site)
        {
            self.second.site = site.clone();
            return;
        }
        let preview = self.left_preview();
        if let Some((k, _)) = &mut self.pending
            && (k.starts_with("left.") || preview && k == "sites.preview")
        {
            *k = "obsolete".into();
        }
        self.queue
            .retain(|(k, _)| !k.starts_with("left.") && !(preview && k == "sites.preview"));
        if preview
            || self.dialog == Dialog::SecondPath
            || self.conflict.as_ref().is_some_and(|c| {
                c.request["siteId"] == self.second.site["id"]
                    || c.request["targetSiteId"] == self.second.site["id"]
            })
        {
            self.reset_dialog();
        }
        self.restore_host();
        self.notice = "Left remote changed. Choose it again before copying.".into();
    }

    pub(super) fn second_dialog(&mut self, id: &str) -> bool {
        if self.dialog == Dialog::SecondPath && id == "submit" {
            let path = self.value("path").trim().to_owned();
            if path.starts_with('/') {
                self.reset_dialog();
                self.browse_second(&path, false);
            } else {
                self.notice = "Enter an absolute remote path.".into();
            }
            return true;
        }
        if self.dialog != Dialog::Second || matches!(id, "prev" | "forward") {
            return false;
        }
        if id == "leftHost" && (self.local_allowed() || has(&self.hello, "folders")) {
            self.reset_dialog();
            self.restore_host();
            self.two = true;
            self.follow_local();
        } else if let Some(key) = id.strip_prefix("left:")
            && has(&self.hello, "sitesRemoteCopy")
            && let Some(site) = self
                .sites
                .iter()
                .find(|v| !key.is_empty() && v["id"] == key)
                .cloned()
        {
            self.reset_dialog();
            self.cancel_local_follow();
            self.local_rx = None;
            if !self.has_second() {
                self.second.host = std::mem::take(&mut self.local);
            }
            self.local = Pane {
                sort: text(&site, "sort").into(),
                desc: site["sortDescending"] == true,
                ..Default::default()
            };
            self.second.site = site;
            self.two = true;
            self.push("left.list", json!({}));
        }
        true
    }

    fn browse_second(&mut self, path: &str, refresh: bool) {
        if self.has_second() {
            self.local.ready = false;
            self.local.picked.clear();
            self.push(
                "left.browse",
                json!({"id":self.second.site["id"],"path":path,"refresh":refresh,"limit":500}),
            );
        }
    }

    pub(super) fn second_reply(&mut self, cmd: &str, kind: &str, req: &Value, body: &Value) {
        if cmd == "left.list" {
            if kind != "sites.listResult" || body["ok"] == false {
                self.restore_host();
                self.notice = "Could not verify the left remote. Choose it again.".into();
                return;
            }
            self.update_list(body);
            if self.has_second() && !self.id().is_empty() {
                let path = text(&self.second.site, "lastFolder").to_owned();
                self.browse_second(&path, false);
            }
            return;
        }
        if !self.has_second() || req["id"] != self.second.site["id"] {
            return;
        }
        if kind == "sites.browseResult" && body["ok"] == true && self.local.load_page(req, body) {
            self.notice.clear();
        } else {
            self.local.ready = false;
            self.local.picked.clear();
            self.notice = format!(
                "Left remote: {}. Refresh or open it on the right to review its connection.",
                body["message"]
                    .as_str()
                    .unwrap_or("Could not load this listing")
            );
        }
    }

    pub(super) fn can_between(&self, from_left: bool) -> bool {
        let (source, target) = if from_left {
            (&self.local, &self.site)
        } else {
            (&self.remote, &self.second.site)
        };
        self.two
            && self.has_second()
            && self.local.ready
            && self.remote.ready
            && has(&self.hello, "sitesRemoteCopy")
            && !source.picked.is_empty()
            && target["readOnly"] != true
            && self.hello["readOnly"] != true
    }

    pub(super) fn second_action(&mut self, id: &str) -> bool {
        if id.starts_with("pick:") || id.starts_with("lpick:") {
            self.focus_grid(id.starts_with("lpick:"));
            return false;
        }
        if id == "second" && has(&self.hello, "sitesRemoteCopy") {
            self.reset_dialog();
            self.dialog = Dialog::Second;
            return true;
        }
        if !self.has_second() {
            return false;
        }
        let pane = &self.local;
        let path = pane.path.clone();
        match id {
            "leftPreview" => self.start_preview_side(true),
            "leftCopyPath" if self.can_copy_left_path() => {
                let paths = self.left_paths().unwrap();
                self.notice = if !mdshared_ui::platform::set_clipboard_text(&paths) {
                    "Could not copy to the clipboard."
                } else if paths.contains('\n') {
                    "Paths copied."
                } else {
                    "Path copied."
                }
                .into();
            }
            "one" => {
                self.restore_host();
                self.local_navigation_action("one");
            }
            "leftPath" => self.single(Dialog::SecondPath, "path", "Left remote folder", &path),
            "leftRefresh" => self.browse_second(&path, true),
            "leftUp" => {
                let parent = path
                    .trim_end_matches('/')
                    .rsplit_once('/')
                    .map_or("", |(p, _)| p);
                self.browse_second(if parent.is_empty() { "/" } else { parent }, false)
            }
            "leftMore"
                if pane.ready && pane.total > pane.items.len() && !pane.listing.is_empty() =>
            {
                let req = json!({"id":self.second.site["id"],"path":path,"offset":pane.items.len(),"limit":500,"listing":pane.listing});
                self.push("left.browse", req);
            }
            "toLeft" | "toRight" => self.prepare_between(id == "toRight"),
            _ if id.starts_with("leftDir:") && pane.ready => {
                if let Some(v) = id[8..]
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| pane.items.get(i))
                    && folder(v)
                    && leaf(name(v))
                {
                    let next = join(&path, name(v));
                    self.browse_second(&next, false);
                }
            }
            "local" | "localRefresh" | "localUp" | "upload" | "download" | "sync" => {}
            _ if id.starts_with("ldir:") => {}
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(left: &str) -> Sites {
        let right = json!({"id":"r","revision":"11111111111111111111111111111111","name":"Right","host":"right.example","lastFolder":"/right"});
        let mut s = Sites {
            visible: true,
            hello: json!({"capabilities":["sites","sitesRemoteCopy","folders","sitesReviewGuard"],"managed":true}),
            site: right.clone(),
            sites: vec![
                right,
                json!({"id":"l","revision":"22222222222222222222222222222222","name":"Left","host":"left.example","lastFolder":"/left"}),
            ],
            ..Default::default()
        };
        s.local.path = "/host".into();
        s.remote.ready = true;
        s.remote.path = "/right".into();
        s.remote.listing = "R".into();
        s.remote.items.push(json!({"name":"right.txt"}));
        s.remote.picked.insert(0);
        assert!(s.action("sites.second").is_none());
        assert_eq!(
            s.action(&format!("sites.left:{left}")).unwrap().0,
            "sites.list"
        );
        s.reply("sites.listResult", &json!({"sites":s.sites}));
        let (k, b) = s.next_command().unwrap();
        assert_eq!(k, "sites.browse");
        assert_eq!(b["id"], left);
        s.reply("sites.browseResult",&json!({"ok":true,"path":b["path"],"listing":"L","total":3,"items":[{"name":"sub","isFolder":true},{"name":"left.txt"}]}));
        assert!(s.next_command().is_none());
        s.action("sites.lpick:1");
        s
    }

    #[test]
    fn left_paths_use_only_the_left_listing_and_reject_ambiguous_lines() {
        let mut s = opened("l");
        assert_eq!(s.left_paths().as_deref(), Some("/left/left.txt"));
        s.local.picked.insert(0);
        assert_eq!(s.left_paths().as_deref(), Some("/left/sub\n/left/left.txt"));
        s.local.items[1]["name"] = json!("a\nb");
        assert!(s.left_paths().is_none());
        s.local.picked.clear();
        assert_eq!(s.left_paths().as_deref(), Some("/left"));
        s.second.site["host"] = json!("swapped");
        assert!(!s.can_copy_left_path());
    }

    #[test]
    fn space_previews_the_focused_pane_without_falling_back_to_the_other_selection() {
        let mut s = opened("l");
        let space = Event::Key(mdshared_ui::host::KeyPress {
            name: Some(KeyName::Space),
            mods: Default::default(),
            text: None,
            repeat: false,
        });
        s.remote.items[0]["isFolder"] = json!(false);
        assert!(!s.preview_key(&space));
        s.local.items[1]["isFolder"] = json!(false);
        assert!(s.preview_key(&space));
        assert_eq!(s.next_command().unwrap().1["id"], "l");
    }

    #[test]
    fn left_preview_is_bound_to_its_own_listing_and_authorization() {
        for change in 0..4 {
            let mut s = opened("l");
            s.local.items[1]["isFolder"] = json!(false);
            let (op, req) = s.action("sites.leftPreview").unwrap();
            assert_eq!(op, "sites.preview");
            assert_eq!(req["id"], "l");
            assert_eq!(req["path"], "/left/left.txt");
            match change {
                0 => s.remote.picked.clear(),
                1 => s.local.listing.clear(),
                2 => s.local.items[1]["size"] = json!(12),
                _ => {
                    let mut sites = s.sites.clone();
                    sites[1]["authorizationRevision"] = json!("new");
                    s.reply("sites.changed", &json!({"sites":sites}));
                    assert!(!s.modal());
                }
            }
            s.reply(
                "sites.previewResult",
                &json!({"ok":true,"name":"left.txt","kind":"text",
                "mimeType":"text/plain","size":3,"truncated":false,"data":"YWJj"}),
            );
            assert_eq!(s.left_preview(), change == 0);
            assert!(s.next_command().is_none());
        }
    }

    #[test]
    fn left_navigation_is_independent_even_on_the_same_site() {
        let mut s = opened("r");
        assert!(s.action("sites.toRight").is_none() && !s.modal());
        assert!(s.notice.contains("same folder"));
        let (_, b) = s.action("sites.leftDir:0").unwrap();
        assert_eq!(b["path"], "/right/sub");
        s.reply("sites.browseResult",&json!({"ok":true,"path":"/right/sub","listing":"sub","items":[{"name":"nested"}],"total":2}));
        assert!(s.local.picked.is_empty());
        assert_eq!(s.remote.selection()[0]["name"], "right.txt");
        let (_, b) = s.action("sites.leftMore").unwrap();
        assert_eq!(b["listing"], "sub");
        s.reply(
            "sites.browseResult",
            &json!({"ok":true,"path":"/right/sub","listing":"changed","offset":1}),
        );
        assert!(!s.local.ready);
        assert_eq!(s.remote.listing, "R");
        assert_eq!(s.action("sites.leftUp").unwrap().1["path"], "/right");
        s.reply("error", &json!({"problem":"hostKeyChanged"}));
        assert!(s.next_command().is_none() && !s.modal() && s.remote.ready);
    }

    #[test]
    fn arrows_review_both_endpoints_and_never_send_a_host_folder() {
        for (id, src, dst, file) in [
            ("toLeft", "r", "l", "right.txt"),
            ("toRight", "l", "r", "left.txt"),
        ] {
            let mut s = opened("l");
            assert!(s.action(&format!("sites.{id}")).is_none());
            let c = s.conflict.as_ref().unwrap();
            let route = s.review_route(&c.request, &c.destination);
            assert!(route[1].contains(if src == "l" {
                "left.example"
            } else {
                "right.example"
            }));
            assert!(s.action("sites.continue").is_none());
            s.last_page = 0;
            let (k, b) = s.action("sites.continue").unwrap();
            assert_eq!(k, "sites.transfer.start");
            assert_eq!(b["direction"], "between");
            assert_eq!(b["siteId"], src);
            assert_eq!(b["targetSiteId"], dst);
            assert_eq!(b["names"][0]["name"], file);
            assert!(b.get("localFolder").is_none());
        }
    }

    #[test]
    fn left_changes_invalidate_reviews_and_late_pages() {
        for action in ["sites.toRight", "sites.toLeft", "sites.leftMore"] {
            let mut s = opened("l");
            s.action(action);
            let mut sites = s.sites.clone();
            sites[1]["host"] = json!("changed.example");
            s.reply("sites.changed", &json!({"sites":sites}));
            assert!(!s.modal() && !s.has_second());
            s.reply("sites.browseResult", &json!({"ok":true,"path":"/stale"}));
            assert_eq!(s.local.path, "/host");
            assert!(s.next_command().is_none());
        }
    }

    #[test]
    fn endpoint_change_stops_unsent_conflict_batches() {
        let mut s = opened("l");
        s.local.picked.insert(0);
        s.remote.items.push(json!({"name":"LEFT.txt"}));
        s.action("sites.toRight");
        assert_eq!(s.conflict.as_ref().unwrap().pairs.len(), 1);
        s.last_page = 0;
        s.action("sites.replace");
        let (_, first) = s.action("sites.continue").unwrap();
        assert_eq!(first["conflict"], "skip");
        assert_eq!(s.queue.front().unwrap().1["conflict"], "replace");
        let mut sites = s.sites.clone();
        sites[1]["authorizationRevision"] = json!("c13ef53b09a84de5ab4d63a9ca804684");
        s.reply("sites.changed", &json!({"sites":sites}));
        assert!(s.queue.is_empty());
    }

    #[test]
    fn left_is_browse_and_copy_only() {
        let mut s = opened("l");
        for id in [
            "local",
            "localRefresh",
            "localUp",
            "ldir:0",
            "sync",
            "upload",
            "download",
            "leftDelete",
            "leftRename",
        ] {
            assert!(s.action(&format!("sites.{id}")).is_none() && !s.modal());
        }
        s.second.site["readOnly"] = json!(true);
        assert!(!s.can_between(false) && s.can_between(true));
        s.action("sites.second");
        s.action("sites.leftHost");
        assert_eq!(s.local.path, "/host");
        assert!(!s.has_second());
    }
}

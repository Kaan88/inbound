use super::{Options, root};

const KEY_NOTICE: &str =
    "Your TorBox API key isn't saved. Select Save key or discard the typed key.";

impl Options {
    fn field_page(&self, key: &str) -> usize {
        let name = match root(key) {
            "$secret" => "TorBox account",
            "$archive" => "Extraction",
            "$web" if self.managed => "Web UI on this PC",
            "$sites" if self.managed => "Remote files on this PC",
            "$web" => "Web UI",
            "$sites" => "Remote files",
            "eventSoundFiles" if self.managed => "Sounds on this PC",
            "eventSoundFiles" => "Sounds",
            "theme" | "updateCheckIntervalHours" | "autoCheckUpdates" if self.managed => "This PC",
            _ if self.managed => "Server",
            "defaultDownloadDirectory"
            | "categoryFolders"
            | "favoriteFolders"
            | "customCategories"
            | "deleteCategoryIds"
            | "useCategoryFolders"
            | "useTorrentCategoryFolders"
            | "torrentCategoryFoldersRoot" => "Save to",
            "postDownloadCommand"
            | "showCompletionDialog"
            | "notifyOnCompletion"
            | "playCompletionSound" => "Downloads",
            "maxConcurrentDownloads"
            | "defaultConnections"
            | "maxConnectionsPerHost"
            | "globalSpeedLimitBytesPerSecond"
            | "connectionProfiles" => "Connection",
            "proxy" => "Proxy",
            "siteLogins" => "Site logins",
            "updateCheckIntervalHours" | "autoCheckUpdates" => "Updates",
            k if k.starts_with("torrent") => "Torrents",
            _ => "General",
        };
        self.pages()
            .iter()
            .position(|p| *p == name)
            .expect("Options page")
    }

    pub(super) fn show_unsaved_key(&mut self) {
        self.select_page(self.field_page("$secret.api"));
        self.notice = KEY_NOTICE.into();
    }

    pub(super) fn first_problem(&self) -> Option<(usize, String)> {
        // Compare parse failures, document validation and separate Host contracts
        // before starting either leg of a managed save.
        let mut problems = Vec::new();
        for (key, msg) in &self.invalid {
            problems.push((self.field_page(key), key.as_str(), msg.clone()));
        }
        for model in std::iter::once(&self.model).chain(self.local.iter()) {
            if model.dirty()
                && let Some((key, msg)) = model.first_invalid(|k| self.field_page(k))
            {
                problems.push((self.field_page(key), key, msg));
            }
        }
        if let Some(msg) = self.sound_problem() {
            problems.push((self.field_page("eventSoundFiles"), "", msg));
        }
        if !self.secret("$secret.api").is_empty() {
            problems.push((self.field_page("$secret.api"), "", KEY_NOTICE.into()));
        }
        if self.extra["archive"]["destination"] == "folder"
            && self.display("$archive.folder").trim().is_empty()
        {
            problems.push((
                self.field_page("$archive"),
                "",
                "Choose an extraction folder.".into(),
            ));
        }
        problems
            .into_iter()
            .min_by_key(|(page, key, _)| (*page, *key))
            .map(|(page, _, msg)| (page, msg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::{Editor, json};

    fn open(managed: bool) -> Options {
        let mut o = Options::default();
        let h = json!({"capabilities":["settings","settingsCompareAndSwap","updater","remote","torrents"]});
        let settings = json!({"revision":1,"customCategories":[
            {"id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","name":"A","extensions":[]},
            {"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","name":"B","extensions":[]}]});
        o.open(&h, &settings, managed);
        if managed {
            o.attach_local(&h, &settings);
        }
        o
    }

    #[test]
    fn undo_restores_order_edits_and_absent_deletion_list() {
        let mut o = open(false);
        o.action("options.page:1");
        o.edit("customCategories.0.name", "Edited");
        o.action("options.remove:customCategories:0");
        o.action("options.remove:customCategories:0");
        o.action("options.undo:customCategories:1");
        assert_eq!(o.get("customCategories.0.name"), "B");
        assert_eq!(
            o.get("deleteCategoryIds"),
            &json!(["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"])
        );
        o.action("options.undo:customCategories");
        assert_eq!(o.get("customCategories.0.name"), "Edited");
        o.edit("customCategories.0.name", "A");
        assert!(!o.dirty());
    }

    #[test]
    fn torrent_proxy_checks_both_pages_before_saving() {
        let mut o = open(false);
        o.action("options.toggle:torrentUseProxy");
        for (proxy, reason) in [
            (json!(null), "Set one there first"),
            (json!({"mode":"none"}), "Set one there first"),
            (json!({"mode":"system"}), "system proxy"),
            (
                json!({"mode":"manual","address":"SOCKS4://host:80"}),
                "SOCKS4 ",
            ),
            (
                json!({"mode":"manual","address":"socks4a://host:80"}),
                "SOCKS4a",
            ),
            (json!({"mode":"manual","address":"host"}), "host and port"),
        ] {
            o.model.set("proxy", proxy);
            assert!(o.action("options.apply").is_none());
            assert!(o.notice.contains(reason), "{}", o.notice);
            let page = if reason == "host and port" {
                "Proxy"
            } else {
                "Torrents"
            };
            assert_eq!(o.pages()[o.page], page);
        }
        for address in [
            "host:80",
            "http://host:80",
            "https://host:443",
            "socks5://host:1080",
        ] {
            o.model
                .set("proxy", json!({"mode":"manual","address":address}));
            assert!(o.first_problem().is_none());
        }
        o.model.set("proxy", json!({"mode":"system"}));
        o.action("options.toggle:torrentUseProxy");
        assert_eq!(o.action("options.apply").unwrap().0, "settings.get");
    }

    #[test]
    fn validation_follows_navigation_order_across_contracts() {
        let mut o = open(false);
        o.edit("torrentListenPort", "bad");
        o.edit("updateCheckIntervalHours", "169");
        o.edit("maxConcurrentDownloads", "bad");
        o.edit("defaultDownloadDirectory", "");
        for (page, key, fix) in [
            ("Save to", "defaultDownloadDirectory", "C:/new"),
            ("Connection", "maxConcurrentDownloads", "2"),
            ("Updates", "updateCheckIntervalHours", "24"),
            ("Torrents", "torrentListenPort", "8080"),
        ] {
            assert!(o.action("options.apply").is_none());
            assert_eq!(o.pages()[o.page], page);
            o.edit(key, fix);
        }
        assert_eq!(o.action("options.apply").unwrap().0, "settings.get");
    }

    #[test]
    fn typed_key_survives_validate_and_blocks_save_and_close_on_both_routes() {
        for managed in [false, true] {
            let mut o = open(managed);
            o.editors
                .insert("$secret.api".into(), Editor::new("typed", true, false));
            o.action("options.validate");
            o.reply("remote.account.result", &json!({"ok":true}));
            for action in ["options.apply", "options.ok", "options.cancel"] {
                o.select_page(0);
                assert!(o.action(action).is_none());
                assert!(o.visible() && o.dirty() && !o.busy());
                assert_eq!(o.pages()[o.page], "TorBox account");
                assert_eq!(o.notice, KEY_NOTICE);
            }
            o.action("options.discardKey");
            o.action("options.cancel");
            assert!(!o.visible());
        }
    }
}

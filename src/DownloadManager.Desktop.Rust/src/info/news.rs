//! Local desktop notes. Only feature availability comes from the active Host.
use super::{CHANGELOG, Info, Page, Value, items, place, version};
use std::{
    collections::HashSet,
    env, fmt, fs,
    path::Path,
    sync::LazyLock,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Release([u32; 4]);

impl Release {
    fn parse(s: &str) -> Option<Self> {
        let mut parts = [0; 4];
        let mut count = 0;
        for part in s.trim().trim_start_matches(['v', 'V']).split('.') {
            let n = part.parse::<i32>().ok()?;
            *parts.get_mut(count)? = n.try_into().ok()?;
            count += 1;
        }
        (count >= 2).then_some(Self(parts))
    }

    pub(super) fn url(self) -> String {
        format!("https://github.com/Kaan88/inbound/releases/tag/v{self}")
    }
}

impl fmt::Display for Release {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d] = self.0;
        write!(f, "{a}.{b}.{c}")?;
        if d != 0 {
            write!(f, ".{d}")?;
        }
        Ok(())
    }
}

fn installed() -> Option<Release> {
    fn read(root: &Path) -> Option<Release> {
        let bytes = fs::read(root.join("install.json")).ok()?;
        let data: Value =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes)).ok()?;
        data.get("channel")?;
        Release::parse(data["version"].as_str()?)
    }
    if let Some(root) = env::var_os("DOWNLOADMANAGER_INSTALL_ROOT")
        .filter(|s| !s.to_string_lossy().trim().is_empty())
    {
        return read(Path::new(&root));
    }
    let exe = env::current_exe().ok()?;
    let app = exe.parent()?;
    if cfg!(target_os = "linux")
        && env::var_os("APPIMAGE").is_some_and(|p| Path::new(&p).is_absolute())
        && env::var_os("APPDIR").is_some_and(|p| Path::new(&p).is_absolute() && app.starts_with(p))
    {
        return Release::parse(version());
    }
    if cfg!(target_os = "macos")
        && let Some(resources) = app.parent()
        && resources.ends_with("Contents/Resources")
        && let Some(contents) = resources.parent()
        && contents.join("Info.plist").is_file()
        && contents
            .parent()?
            .extension()?
            .to_str()?
            .eq_ignore_ascii_case("app")
    {
        return Release::parse(version());
    }
    app.ancestors().take(5).find_map(read)
}

static INSTALLED: LazyLock<Option<Release>> = LazyLock::new(installed);
static VERSIONS: LazyLock<Vec<(Release, Value)>> =
    LazyLock::new(|| versions(serde_json::from_str(CHANGELOG).unwrap_or_default()));

fn versions(mut data: Value) -> Vec<(Release, Value)> {
    let mut entries: Vec<_> = data["versions"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter_map(|v| Some((Release::parse(v["version"].as_str()?)?, v.take())))
        .collect();
    entries.sort_by_key(|(v, _)| std::cmp::Reverse(*v));
    entries
}

pub(super) fn provider_id(tag: &str) -> bool {
    (2..=32).contains(&tag.len())
        && tag.as_bytes()[0].is_ascii_lowercase()
        && tag
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[derive(Default)]
pub(super) struct News {
    pub managed: bool,
    pub offered: bool,
    pub torrents: bool,
    pub providers: HashSet<String>,
    newer: HashSet<String>,
    pub after: Option<(Release, bool)>,
    pub preview: Option<(Release, Value)>,
    decided: bool,
    waiting: Option<Instant>,
    known: bool,
}

impl News {
    pub fn current(&self) -> Release {
        if let Some((version, _)) = self.preview {
            return version;
        }
        INSTALLED
            .or_else(|| Release::parse(version()))
            .unwrap_or(Release([0; 4]))
    }

    pub fn entries(&self) -> impl Iterator<Item = &(Release, Value)> {
        self.through(self.current())
    }

    fn through(&self, current: Release) -> impl Iterator<Item = &(Release, Value)> {
        let after = self.after;
        let entries = if self.preview.is_some() {
            self.preview.as_slice()
        } else {
            VERSIONS.as_slice()
        };
        entries.iter().filter(move |(v, _)| {
            after.map_or(*v == current, |(lower, _)| lower < *v && *v <= current)
        })
    }

    pub fn reply(&mut self, kind: &str, body: &Value) {
        match kind {
            "settings.changed" | "settings.result" | "jobs.snapshot" => {
                self.torrents = body.get("settings").unwrap_or(body)["torrentsEnabled"] == true;
            }
            "accounts.snapshot" | "remote.account.result" => {
                let Some(accounts) = body["accounts"].as_array() else {
                    return;
                };
                if kind == "accounts.snapshot" {
                    self.providers.retain(|id| self.newer.contains(id));
                    self.known = true;
                }
                for account in accounts {
                    let Some(id) = account["provider"].as_str() else {
                        continue;
                    };
                    let id = id.to_ascii_lowercase();
                    if kind == "accounts.snapshot" && self.newer.contains(&id) {
                        continue;
                    }
                    if kind != "accounts.snapshot" && !self.known {
                        self.newer.insert(id.clone());
                    }
                    if account["hasKey"] == true && account["keyUnreadable"] != true {
                        self.providers.insert(id);
                    } else {
                        self.providers.remove(&id);
                    }
                }
                if kind == "accounts.snapshot" {
                    self.newer.clear();
                }
            }
            _ => {}
        }
    }
}

impl Info {
    /// Preview a local catalog in the open manual dialog. Never accept notes via IPC.
    pub fn preview_release(&mut self, version: &str, catalog: Value) -> bool {
        let Some(current) = Release::parse(version) else {
            return false;
        };
        if self.page != Page::News || self.news.after.is_some() {
            return false;
        }
        self.news.preview = versions(catalog).into_iter().find(|(v, _)| *v == current);
        self.news.preview.is_some()
    }

    pub fn set_managed(&mut self, managed: bool) {
        if self.news.managed != managed {
            self.news.managed = managed;
            self.news.providers.clear();
            self.news.newer.clear();
            self.news.known = false;
            self.news.waiting = None;
            self.news.offered = false;
            self.news.torrents = false;
            self.status = Value::Null;
        }
    }

    /// Reset per-connection features without resetting the process startup decision.
    pub fn ready(&mut self, managed: bool, hello: &Value, settings: &Value) {
        self.set_managed(managed);
        self.status = Value::Null;
        self.news.providers.clear();
        self.news.newer.clear();
        self.news.known = false;
        self.news.offered = items(&hello["capabilities"])
            .iter()
            .any(|c| c == "torrents");
        self.news.reply("settings.changed", settings);
    }

    pub(super) fn has_desktop(&self, entry: &Value) -> bool {
        items(&entry["sections"])
            .iter()
            .flat_map(|s| items(&s["items"]))
            .any(|line| line["text"].is_string() && place(line, self) == Some(""))
    }

    /// Tick after the first local snapshot. Persist a returned marker before painting.
    pub(crate) fn awaiting_accounts(&self) -> bool {
        !self.news.decided && !self.news.known && self.news.waiting.is_some()
    }

    pub fn startup(
        &mut self,
        seen: Option<&str>,
        had_state: bool,
        can_show: bool,
    ) -> Option<String> {
        self.decide(*INSTALLED, seen, had_state && cfg!(windows), can_show)
    }

    fn decide(
        &mut self,
        installed: Option<Release>,
        seen: Option<&str>,
        guess: bool,
        can_show: bool,
    ) -> Option<String> {
        if self.news.managed || self.news.decided {
            return None;
        }
        self.news.decided = true;
        let current = installed?;
        let marker = seen.and_then(Release::parse);
        let after = match marker {
            Some(last) if last >= current => return None,
            Some(last) => last,
            None if guess && current > Release([0, 7, 1, 0]) => Release([0, 7, 1, 0]),
            None => return Some(current.to_string()),
        };
        if !self.news.known
            && self.news.waiting.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(3)
        {
            self.news.decided = false;
            return None;
        }
        if VERSIONS
            .iter()
            .any(|(v, entry)| after < *v && *v <= current && self.has_desktop(entry))
        {
            if !can_show || self.visible() {
                return None; // Busy: keep the old marker for the next start.
            }
            self.close();
            self.news.after = Some((after, marker.is_some()));
            self.page = Page::News;
        }
        Some(current.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numeric_versions_only_in_release_links() {
        assert_eq!(
            Release::parse(" V0.9 ").unwrap().url(),
            "https://github.com/Kaan88/inbound/releases/tag/v0.9.0"
        );
        assert_eq!(Release::parse("0.9.3.0"), Release::parse("0.9.3"));
        assert!(Release::parse("0.10") > Release::parse("0.9.3.1"));
        for bad in [
            "0",
            "1.2.3.4.5",
            "1.2/../latest",
            "1.2?x",
            "https://example.org",
        ] {
            assert!(Release::parse(bad).is_none());
        }
    }

    #[test]
    fn startup_records_fresh_or_empty_but_keeps_marker_on_rollback_or_conflict() {
        let current = Release::parse("0.9.3");
        for (installed, seen, expected) in [
            (None, Some("0.9"), None),
            (current, None, Some("0.9.3")),
            (current, Some("0.9.3.0"), None),
            (current, Some("0.10"), None),
            (current, Some("0.9.2"), None), // busy dialog
            (Release::parse("0.9.3.1"), Some("0.9.3"), Some("0.9.3.1")),
        ] {
            let mut ui = Info::default();
            ui.reply("accounts.snapshot", &json!({"accounts":[]}));
            assert_eq!(
                ui.decide(installed, seen, false, false).as_deref(),
                expected
            );
            assert!(!ui.visible());
            assert!(ui.decide(installed, seen, false, true).is_none());
        }
    }

    #[test]
    fn startup_waits_for_local_accounts_and_opens_intervening_versions_once() {
        let mut ui = Info::default();
        let current = Release::parse("0.9.2").unwrap();
        let start = |ui: &mut Info| ui.decide(Some(current), Some("v0.9"), true, true);
        ui.set_managed(true);
        assert_eq!(start(&mut ui), None);
        ui.ready(false, &Value::Null, &Value::Null);
        assert_eq!(start(&mut ui), None);
        ui.reply("accounts.snapshot", &json!({"accounts":[]}));
        assert_eq!(start(&mut ui).as_deref(), Some("0.9.2"));
        assert!(ui.visible());
        assert_eq!(
            ui.news
                .through(current)
                .map(|(v, _)| v.to_string())
                .collect::<Vec<_>>(),
            ["0.9.2", "0.9.1"]
        );
        ui.close();
        assert_eq!(start(&mut ui), None);
        assert_eq!(ui.news.through(current).count(), 1);
        let mut legacy = Info::default();
        legacy.news.waiting = Some(Instant::now() - Duration::from_secs(4));
        assert!(legacy.decide(Some(current), None, true, true).is_some());
        assert_eq!(legacy.news.after, Some((Release([0, 7, 1, 0]), false)));
    }

    #[test]
    fn first_snapshot_merges_untouched_providers_without_reversing_early_deltas() {
        let mut ui = Info::default();
        ui.ready(false, &Value::Null, &Value::Null);
        for (provider, enabled) in [("TorBox", false), ("New-Key", true)] {
            ui.reply(
                "remote.account.result",
                &json!({"accounts":[{"provider":provider,"hasKey":enabled}]}),
            );
        }
        assert!(!ui.news.known);
        let snapshot = json!({"accounts":[
            {"provider":"torbox","hasKey":true},
            {"provider":"new-key","hasKey":false},
            {"provider":"other","hasKey":true}
        ]});
        ui.reply("accounts.snapshot", &snapshot);
        assert!(ui.news.known);
        assert_eq!(
            ui.news.providers,
            HashSet::from(["new-key".into(), "other".into()])
        );
        ui.reply("accounts.snapshot", &snapshot);
        assert_eq!(
            ui.news.providers,
            HashSet::from(["torbox".into(), "other".into()])
        );
    }

    #[test]
    fn account_deltas_revoke_only_the_affected_provider() {
        let mut ui = Info::default();
        let line = json!({"tags":["desktop","torbox","test-id"]});
        ui.reply(
            "accounts.snapshot",
            &json!({"accounts":[{"provider":"TorBox","hasKey":true}]}),
        );
        assert_eq!(place(&line, &ui), None);
        ui.reply(
            "remote.account.result",
            &json!({"accounts":[{"provider":"Test-ID","hasKey":true}]}),
        );
        ui.open("whats-new", &Value::Null, &[]);
        assert_eq!(place(&line, &ui), Some(""));
        ui.reply(
            "remote.account.result",
            &json!({"accounts":[{"provider":"TorBox","hasKey":true,"keyUnreadable":true}]}),
        );
        assert_eq!(place(&line, &ui), None);
        assert!(ui.news.providers.contains("test-id"));
        ui.reply("accounts.snapshot", &json!({"accounts":[]}));
        assert!(ui.news.providers.is_empty());
        ui.set_managed(true);
        assert_eq!(place(&json!({"tags":["torrents"]}), &ui), Some(""));
    }
}

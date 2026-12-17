//! One Options transaction per connection. `save` reads, `take_request` commits.
//! Route replies by connection and request ID; HostHelloDto has no stable target ID.
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Reading {
        saw_change: bool,
    },
    Staged,
    Writing {
        push: Option<Value>,
    },
}

#[derive(Default)]
pub struct SettingsModel {
    hello: Value,
    managed: bool,
    original: Value,
    draft: Value,
    phase: Phase,
    replacement: Option<(Value, Value, bool)>,
    error: String,
}

fn revision(settings: &Value) -> Option<i64> {
    settings["revision"].as_i64().filter(|n| *n >= 0)
}

// Passwords are write-only. Don't echo an unexpected secret or a clear instruction
// from a snapshot, even when the only edited field is on another page.
fn snapshot(settings: &Value) -> Value {
    let mut copy = settings.clone();
    if let Some(proxy) = copy.get_mut("proxy").and_then(Value::as_object_mut) {
        proxy.remove("password");
        if proxy.contains_key("clearPassword") {
            proxy.insert("clearPassword".into(), false.into());
        }
    }
    if let Some(rows) = copy.get_mut("siteLogins").and_then(Value::as_array_mut) {
        for row in rows.iter_mut().filter_map(Value::as_object_mut) {
            row.remove("password");
        }
    }
    copy
}

impl SettingsModel {
    /// Load a HostHelloDto and the full SettingsDto from snapshot.settings.
    /// A second load cannot silently retarget edits, even between identical Hosts.
    pub fn load(&mut self, hello: &Value, settings: &Value, managed: bool) {
        if self.dirty() {
            // Cancel an unsent write, even if the caller replaces the connection
            // between receiving the read result and draining take_request().
            self.phase = Phase::Idle;
            self.replacement = Some((hello.clone(), snapshot(settings), managed));
            self.error =
                "Options changed connection or were reloaded. Discard edits to reload.".into();
            return;
        }
        self.hello = hello.clone();
        self.managed = managed;
        self.accept(settings);
    }

    fn accept(&mut self, settings: &Value) {
        self.original = snapshot(settings);
        self.draft = self.original.clone();
        self.error.clear();
        if !self.writable() {
            self.error = "Read only: this Host did not provide revision-checked settings.".into();
        }
    }

    pub fn discard(&mut self) {
        if self.busy() {
            return;
        }
        if let Some((hello, settings, managed)) = self.replacement.take() {
            self.hello = hello;
            self.managed = managed;
            self.accept(&settings);
        } else {
            self.draft = self.original.clone();
            if self.writable() {
                self.error.clear();
            }
        }
    }

    pub fn value(&self, key: &str) -> &Value {
        &self.draft[key]
    }

    pub fn dirty(&self) -> bool {
        self.original != self.draft
    }

    pub fn busy(&self) -> bool {
        !matches!(self.phase, Phase::Idle)
    }

    pub fn error(&self) -> &str {
        &self.error
    }

    fn has(&self, capability: &str) -> bool {
        self.hello["capabilities"]
            .as_array()
            .is_some_and(|caps| caps.iter().any(|item| item == capability))
    }

    // Both Unix desktops report hostKind "linux". The Mac clipboard helper
    // can start after the initial hello, so "tray" isn't a reliable gate.
    pub(crate) fn supports_desktop_option(&self, key: &str) -> bool {
        !self.managed
            && match key {
                "clipboardMonitoring" | "playCompletionSound" | "eventSoundFiles" => {
                    cfg!(any(windows, target_os = "macos"))
                }
                "pauseOnCostlyNetworkOrLowPower" => self.has("savingPauses"),
                "autoCheckUpdates" | "updateCheckIntervalHours" => self.has("updater"),
                _ => false,
            }
    }

    fn writable(&self) -> bool {
        self.has("settings")
            && self.has("settingsCompareAndSwap")
            && revision(&self.original).is_some()
    }

    fn bridge(&self) -> bool {
        self.managed && self.hello["hostKind"] != "server"
    }

    // Options subset of WebSettingsRules and RemoteSettingsRules. Schedules,
    // queues, history, updater trust and unrecognized fields just round-trip.
    pub fn allowed(&self, key: &str) -> bool {
        if self.busy() || self.replacement.is_some() || !self.writable() {
            return false;
        }
        let local = !self.managed;
        let full = !self.bridge();
        match key {
            "defaultConnections"
            | "maxConcurrentDownloads"
            | "maxConnectionsPerHost"
            | "connectionProfiles"
            | "globalSpeedLimitBytesPerSecond"
            | "useCategoryFolders"
            | "customCategories"
            | "deleteCategoryIds"
            | "defaultQueueId" => true,
            "defaultDownloadDirectory"
            | "categoryFolders"
            | "favoriteFolders"
            | "proxy"
            | "siteLogins"
            | "autoResumeUnfinishedOnStartup" => full,
            "launchAtStartup"
            | "closeWindowCompletely"
            | "browserIntegrationEnabled"
            | "excludedFileExtensions"
            | "excludedHosts"
            | "interceptedFileExtensions"
            | "notifyOnCompletion"
            | "showCompletionDialog"
            | "theme"
            | "allowLocalNetwork"
            | "preventSleepWhileDownloading" => local,
            "clipboardMonitoring"
            | "playCompletionSound"
            | "eventSoundFiles"
            | "pauseOnCostlyNetworkOrLowPower"
            | "autoCheckUpdates"
            | "updateCheckIntervalHours" => self.supports_desktop_option(key),
            "postDownloadCommand" => full && self.has("programSettings"),
            "allowSystemCompletionActions" => {
                full && self.has("programSettings") && self.has("completionActions")
            }
            "downloadOnlyOnUnmeteredNetwork" => local && self.has("meteredNetworkRule"),
            "torrentRoute"
            | "torrentChooseFiles"
            | "useTorrentCategoryFolders"
            | "torrentSeedAfterDownload"
            | "torrentSeedRatio"
            | "torrentSeedHours"
            | "torrentUploadLimit"
            | "torrentSeedsAtOnce"
            | "torrentConnectionsPerTorrent"
            | "torrentMaxConnections" => self.has("torrents"),
            "torrentsEnabled"
            | "torrentCategoryFoldersRoot"
            | "torrentListenPort"
            | "torrentUpnp"
            | "torrentDht"
            | "torrentPex"
            | "torrentLsd"
            | "torrentEncryption"
            | "torrentUseProxy" => full && self.has("torrents"),
            "torrentHandler" => local && self.has("torrents"),
            _ => false,
        }
    }

    pub fn set(&mut self, key: &str, value: Value) {
        if !self.allowed(key) {
            return;
        }
        self.error.clear();
        // KeepUnsentTorrentFolders interprets null as "keep the previous folder".
        let value = if key == "torrentCategoryFoldersRoot"
            && (value.is_null() || value.as_str().is_some_and(|s| s.trim().is_empty()))
        {
            if self.original[key].is_null() {
                Value::Null
            } else {
                "".into()
            }
        } else {
            value
        };
        // The IPC serializer omits nulls. Restoring a nullable control to its
        // initial empty state must restore the missing key too.
        if value.is_null() && self.original.get(key).is_none() {
            if let Some(map) = self.draft.as_object_mut() {
                map.remove(key);
            }
        } else {
            self.draft[key] = value;
        }
    }

    pub fn preflight(&self) -> Result<(), String> {
        if self.busy() {
            return Err("Options are already being saved.".into());
        }
        if self.replacement.is_some() || !self.writable() {
            return Err(if self.error.is_empty() {
                "Reload Options before saving.".into()
            } else {
                self.error.clone()
            });
        }
        if !self.dirty() {
            return Err("No changes to save.".into());
        }
        self.validate()
    }
    pub fn save(&mut self) -> Result<(String, Value), String> {
        if let Err(message) = self.preflight() {
            self.error = message.clone();
            return Err(message);
        }
        self.error.clear();
        self.phase = Phase::Reading { saw_change: false };
        Ok(("settings.get".into(), json!({})))
    }

    pub fn take_request(&mut self) -> Option<(String, Value)> {
        if !matches!(self.phase, Phase::Staged) {
            return None;
        }
        self.phase = Phase::Writing { push: None };
        Some((
            "settings.update".into(),
            json!({
                "expectedRevision": self.original["revision"],
                "settings": self.draft,
            }),
        ))
    }

    // Adds can update remembered destinations, category folders and history
    // without advancing the CAS revision. Always start with the entire fresh
    // DTO. Treat lists/maps as one edit: never guess how to merge two writers.
    fn rebase(&mut self, fresh: Value) -> bool {
        let mut next = fresh.clone();
        for (key, edited) in self.draft.as_object().expect("loaded settings") {
            if self.original.get(key) == Some(edited) {
                continue;
            }
            if fresh.get(key) != self.original.get(key) && fresh.get(key) != Some(edited) {
                self.error = format!(
                    "The Host also changed {key}. Review your edits and discard to reload."
                );
                self.replacement = Some((self.hello.clone(), fresh, self.managed));
                self.phase = Phase::Idle;
                return false;
            }
            next[key.as_str()] = edited.clone();
        }
        self.original = fresh;
        self.draft = next;
        if !self.dirty() {
            self.phase = Phase::Idle;
            self.error.clear();
            return false;
        }
        if let Err(message) = self.validate() {
            self.error = message;
            self.phase = Phase::Idle;
            return false;
        }
        true
    }

    fn changed(&mut self, body: &Value) {
        if self.replacement.is_some()
            || revision(body).is_none()
            || revision(body) < revision(&self.original)
        {
            return;
        }
        let fresh = snapshot(body);
        if let Phase::Writing { push } = &mut self.phase {
            if push
                .as_ref()
                .is_none_or(|p| revision(&fresh) >= revision(p))
            {
                *push = Some(fresh);
            }
        } else if matches!(self.phase, Phase::Reading { .. }) {
            // Rebasing can satisfy or conflict with every edit. Neither is a
            // reply: keep the read reserved until its own GET returns.
            if fresh != self.original {
                self.rebase(fresh);
                self.phase = Phase::Reading { saw_change: true };
            }
        } else if !self.dirty() {
            self.accept(&fresh);
        } else if fresh != self.original {
            self.rebase(fresh);
        }
    }

    /// Pass settings.changed pushes separately from the correlated settings.result.
    /// A push can precede our own acknowledgement; it never completes a save.
    pub fn reply(&mut self, kind: &str, body: &Value) {
        if kind == "settings.changed" {
            self.changed(body);
            return;
        }
        if !matches!(self.phase, Phase::Reading { .. } | Phase::Writing { .. })
            || !matches!(kind, "settings.result" | "error")
        {
            return;
        }
        let phase = std::mem::take(&mut self.phase);
        if self.replacement.is_some() {
            return;
        }
        let settings = &body["settings"];
        if kind != "settings.result" || body["ok"] != true {
            // Never rebase a stale draft onto the revision in a refusal.
            self.error = body["error"]
                .as_str()
                .or_else(|| body["message"].as_str())
                .unwrap_or("Couldn't confirm the save. Reload Options before trying again.")
                .into();
            if revision(settings) > revision(&self.original) {
                self.replacement = Some((self.hello.clone(), snapshot(settings), self.managed));
            }
            return;
        }
        match phase {
            Phase::Reading { saw_change } => {
                let fresh = snapshot(settings);
                if revision(&fresh) < revision(&self.original)
                    || (saw_change
                        && revision(&fresh) == revision(&self.original)
                        && fresh != self.original)
                {
                    self.error = "Settings changed during refresh. Try saving again.".into();
                } else if self.rebase(fresh) {
                    self.phase = Phase::Staged;
                }
            }
            Phase::Writing { push } if revision(settings) > revision(&self.original) => {
                self.accept(
                    push.as_ref()
                        .filter(|p| revision(p) >= revision(settings))
                        .unwrap_or(settings),
                );
            }
            _ => {
                self.error = "Couldn't confirm the save. Reload Options before trying again.".into()
            }
        }
    }

    pub fn original_category(&self, id: &str) -> bool {
        self.original["customCategories"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["id"] == id))
    }

    fn validate_categories(&self) -> Result<(), String> {
        let mut kept = HashSet::new();
        let mut removed = HashSet::new();
        let rows = self.draft["customCategories"]
            .as_array()
            .ok_or("Invalid categories.")?;
        for row in rows {
            let id = category_id(&row["id"])?;
            if !kept.insert(id.to_ascii_lowercase()) {
                return Err("Duplicate category ID.".into());
            }
        }
        if let Some(ids) = self.draft.get("deleteCategoryIds") {
            for value in ids.as_array().ok_or("Invalid category removals.")? {
                let id = category_id(value)?;
                if !self.original_category(id)
                    || kept.contains(&id.to_ascii_lowercase())
                    || !removed.insert(id)
                {
                    return Err(
                        "Only removed categories from the original list can be deleted.".into(),
                    );
                }
            }
        }
        for row in self.original["customCategories"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let id = category_id(&row["id"])?;
            if !kept.contains(&id.to_ascii_lowercase()) && !removed.contains(id) {
                return Err("A category is missing. Confirm its removal before saving.".into());
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        self.first_invalid(|_| 0)
            .map_or(Ok(()), |(_, msg)| Err(msg))
    }

    /// Use the visible page order, independent of the DTO's serialization order.
    pub(crate) fn first_invalid(&self, page: impl Fn(&str) -> usize) -> Option<(&str, String)> {
        let draft = &self.draft;
        let Some(fields) = draft.as_object() else {
            return Some(("", "Reload Options.".into()));
        };
        // Either page can invalidate the other, including during a fresh DTO rebase.
        let check_proxy =
            draft["torrentUseProxy"] == true && !self.bridge() && self.has("torrents");
        fields
            .iter()
            .filter(|(key, v)| self.original.get(key.as_str()) != Some(*v))
            .filter_map(|(key, v)| {
                self.validate_field(key, v)
                    .err()
                    .map(|msg| (key.as_str(), msg))
            })
            .chain(if check_proxy {
                validate_torrent_proxy(&draft["proxy"])
                    .err()
                    .map(|msg| ("torrentUseProxy", msg))
            } else {
                None
            })
            .min_by_key(|(key, _)| (page(key), *key))
    }

    fn validate_field(&self, key: &str, v: &Value) -> Result<(), String> {
        let draft = &self.draft;
        if matches!(key, "customCategories" | "deleteCategoryIds") {
            self.validate_categories()?;
        }
        let range = |min, max| v.as_i64().is_some_and(|n| (min..=max).contains(&n));
        let valid = match key {
            "maxConcurrentDownloads" => range(1, 16),
            "defaultConnections" => range(1, 32),
            "maxConnectionsPerHost" => range(1, 64),
            "updateCheckIntervalHours" => range(1, 168),
            "globalSpeedLimitBytesPerSecond" => v.is_null() || range(0, i64::MAX),
            "defaultQueueId" => {
                range(0, i32::MAX as i64)
                    && (v == 0
                        || draft["queues"]
                            .as_array()
                            .is_some_and(|rows| rows.iter().any(|q| q["id"] == *v)))
            }
            "defaultDownloadDirectory" => nonempty(v),
            "postDownloadCommand" | "torrentCategoryFoldersRoot" => v.is_null() || v.is_string(),
            "theme" => matches!(v.as_str(), Some("System" | "Light" | "Dark")),
            "torrentRoute" => matches!(v.as_str(), Some("ask" | "thisPc" | "provider")),
            "torrentEncryption" => matches!(v.as_str(), Some("prefer" | "require" | "off")),
            "torrentListenPort" => v == 0 || range(1024, 65535),
            "torrentSeedsAtOnce" => range(0, 1000),
            "torrentConnectionsPerTorrent" => v == 0 || range(2, 2000),
            "torrentMaxConnections" => v == 0 || range(10, 20000),
            "torrentUploadLimit" => range(0, i64::MAX),
            "torrentSeedRatio" | "torrentSeedHours" => {
                let limit = if key == "torrentSeedRatio" {
                    100.0
                } else {
                    8760.0
                };
                v.as_f64().is_some_and(|n| (0.0..=limit).contains(&n))
                    && !(draft["torrentSeedRatio"].as_f64() == Some(0.0)
                        && draft["torrentSeedHours"].as_f64() == Some(0.0))
            }
            "connectionProfiles" => v.as_array().is_some_and(|rows| {
                rows.len() <= 50
                    && rows.iter().all(|r| {
                        nonempty(&r["pattern"])
                            && matches!(r["maxConnections"].as_i64(), Some(1..=32))
                    })
            }),
            "favoriteFolders" => {
                let windows = !matches!(self.hello["hostKind"].as_str(), Some("linux" | "server"));
                validate_favorites(v, windows)?;
                true
            }
            "excludedFileExtensions"
            | "excludedHosts"
            | "interceptedFileExtensions"
            | "deleteCategoryIds" => v.as_array().is_some_and(|rows| rows.iter().all(nonempty)),
            "categoryFolders" | "eventSoundFiles" => v
                .as_object()
                .is_some_and(|m| m.values().all(Value::is_string)),
            "customCategories" => v.as_array().is_some_and(|rows| {
                rows.iter().all(|r| {
                    let old = self.original[key]
                        .as_array()
                        .and_then(|a| a.iter().find(|c| c["id"] == r["id"]));
                    nonempty(&r["name"])
                        && nonempty(&r["id"])
                        && r["extensions"]
                            .as_array()
                            .is_some_and(|a| a.iter().all(nonempty))
                        && (!self.bridge()
                            || r["destinationDirectory"]
                                == old.unwrap_or(&Value::Null)["destinationDirectory"])
                })
            }),
            "proxy" => {
                validate_proxy(&self.original[key], v)?;
                true
            }
            "siteLogins" => {
                validate_logins(&self.original[key], v)?;
                true
            }
            _ => v.is_boolean(),
        };
        if !valid {
            return Err(format!("Check the value for {key}."));
        }
        Ok(())
    }
}

fn category_id(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| "Category IDs must contain exactly 32 hexadecimal digits.".into())
}

fn validate_favorites(value: &Value, windows: bool) -> Result<(), String> {
    let rows = value.as_array().ok_or("Invalid favorites.")?;
    if rows.len() > 50 {
        return Err("Keep at most 50 favorite folders.".into());
    }
    let mut seen = HashSet::new();
    for row in rows {
        if !nonempty(&row["path"]) || !row["name"].is_string() {
            return Err("Enter a folder for each favorite.".into());
        }
        // DownloadFolders.TrimEnd retains roots, and PathNames.Comparer
        // follows the target Host, not the machine running this editor.
        let path = text(row, "path")?.trim();
        let trimmed = path.trim_end_matches(['\\', '/']);
        let key = if trimmed.is_empty() || trimmed.ends_with(':') {
            path
        } else {
            trimmed
        };
        if !seen.insert(if windows {
            key.to_uppercase()
        } else {
            key.to_owned()
        }) {
            return Err("Each favorite folder must have a different path.".into());
        }
    }
    Ok(())
}

fn nonempty(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| !s.trim().is_empty() && !s.contains(char::is_control))
}

fn text<'a>(row: &'a Value, key: &str) -> Result<&'a str, String> {
    match &row[key] {
        Value::Null => Ok(""),
        Value::String(s) if !s.contains(char::is_control) => Ok(s),
        _ => Err("Invalid login or proxy field.".into()),
    }
}

// ConfigurableProxy adds http:// to bare authorities. Like ProxyAddress.Compose,
// require an explicit port even for schemes with well-known defaults.
fn proxy_address(address: &str) -> bool {
    let authority = match address.split_once("://") {
        Some((scheme, host))
            if matches!(
                scheme.to_ascii_lowercase().as_str(),
                "http" | "https" | "socks4" | "socks4a" | "socks5"
            ) =>
        {
            host
        }
        Some(_) => return false,
        None => address,
    };
    let Some((host, port)) = authority.trim_end_matches('/').rsplit_once(':') else {
        return false;
    };
    if !port.bytes().all(|b| b.is_ascii_digit()) || !matches!(port.parse::<u16>(), Ok(1..)) {
        return false;
    }
    if let Some(ip) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return ip.parse::<std::net::Ipv6Addr>().is_ok();
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return host.parse::<std::net::Ipv4Addr>().is_ok();
    }
    host.len() <= 253
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
}

fn validate_proxy(old: &Value, proxy: &Value) -> Result<(), String> {
    let address = text(proxy, "address")?.trim();
    let user = text(proxy, "username")?.trim();
    let password = text(proxy, "password")?;
    let clear = proxy["clearPassword"] == true;
    if !matches!(proxy["mode"].as_str(), Some("none" | "system" | "manual"))
        || ((proxy["mode"] == "manual" || !address.is_empty()) && !proxy_address(address))
    {
        return Err("Enter a proxy host and port (1–65535). Enter credentials separately.".into());
    }
    if !password.is_empty() && (clear || password.trim().is_empty()) {
        return Err("Enter a proxy password or clear it, not both.".into());
    }
    if old["hasPassword"] == true
        && !clear
        && password.is_empty()
        && (!address.eq_ignore_ascii_case(text(old, "address")?.trim())
            || user != text(old, "username")?.trim())
    {
        return Err(
            "The proxy or username changed. Enter a new password or explicitly clear it.".into(),
        );
    }
    Ok(())
}

fn validate_torrent_proxy(proxy: &Value) -> Result<(), String> {
    let mode = proxy["mode"].as_str().unwrap_or_default();
    let address = text(proxy, "address")?.trim();
    let scheme = address.split_once("://").map_or("http", |(s, _)| s);
    let problem = if mode.eq_ignore_ascii_case("system") {
        "Torrents can't use the system proxy. Type the proxy in Options > Proxy"
    } else if !mode.eq_ignore_ascii_case("manual") || address.is_empty() {
        "Torrents can use only a proxy typed in Options > Proxy. Set one there first"
    } else if scheme.eq_ignore_ascii_case("socks4") {
        "Torrents can't use a SOCKS4 proxy. Choose SOCKS5 or HTTP in Options > Proxy"
    } else if scheme.eq_ignore_ascii_case("socks4a") {
        "Torrents can't use a SOCKS4a proxy. Choose SOCKS5 or HTTP in Options > Proxy"
    } else if !proxy_address(address) {
        "The proxy address in Options > Proxy needs a host and a port for torrents"
    } else {
        return Ok(());
    };
    Err(format!(
        "{problem}, or turn off \"Use the proxy\" in Options > Torrents."
    ))
}

fn validate_logins(old: &Value, rows: &Value) -> Result<(), String> {
    let mut ids = HashSet::new();
    let id_of = |row: &Value| row["id"].as_str().and_then(|id| Uuid::parse_str(id).ok());
    for row in rows.as_array().ok_or("Invalid site logins.")? {
        let id = id_of(row);
        if row.get("id").is_some() && id.is_none() {
            return Err("Invalid site login ID.".into());
        }
        if let Some(id) = id.filter(|id| !id.is_nil())
            && !ids.insert(id)
        {
            return Err("Duplicate site login ID.".into());
        }
        let site = text(row, "site")?.trim();
        let user = text(row, "username")?.trim();
        if site.is_empty() || site.contains('@') || user.is_empty() {
            return Err("Enter a site and username for each login.".into());
        }
        let previous = old
            .as_array()
            .and_then(|a| a.iter().find(|r| id.is_some() && id_of(r) == id));
        // MapSiteLogins stores passwordless rows. Only a saved credential
        // would be lost if its identity changed without a replacement.
        if text(row, "password")?.is_empty()
            && previous.is_some_and(|r| {
                r["hasPassword"] == true
                    && (!site.eq_ignore_ascii_case(r["site"].as_str().unwrap_or_default().trim())
                        || r["username"].as_str().unwrap_or_default().trim() != user)
            })
        {
            return Err(
                "Re-enter the password for a login whose site or user name changed.".into(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello(kind: &str) -> Value {
        json!({"hostKind":kind,"capabilities":["settings","settingsCompareAndSwap"]})
    }

    fn settings() -> Value {
        json!({"revision":0,"defaultConnections":8,"theme":"Dark",
            "proxy":{"mode":"manual","address":"http://proxy:80","hasPassword":true},
            "siteLogins":[{"id":"628926f1-8547-413b-8274-a616527c17c5","site":"example.org","username":"one","hasPassword":true}],
            "queues":[{"id":1,"generation":"opaque"}],"future":{"untouched":true}})
    }

    fn refresh(m: &mut SettingsModel, fresh: &Value) {
        assert_eq!(m.save().unwrap(), ("settings.get".into(), json!({})));
        assert!(m.busy() && m.take_request().is_none());
        m.reply("settings.result", &json!({"ok":true,"settings":fresh}));
    }

    #[test]
    fn switch_even_between_identical_servers_requires_discard() {
        let mut m = SettingsModel::default();
        m.load(&hello("server"), &settings(), true);
        m.set("defaultConnections", 12.into());
        m.load(&hello("server"), &settings(), true);
        assert!(m.dirty() && m.save().is_err());
        m.discard();
        assert!(!m.dirty());
        assert_eq!(m.value("defaultConnections"), 8);
        m.set("defaultConnections", 10.into());
        m.save().unwrap();
        m.load(&hello("windows"), &settings(), false);
        m.reply(
            "settings.result",
            &json!({"ok":true,"settings":{"revision":1}}),
        );
        assert!(m.take_request().is_none());
        m.discard();
        assert!(m.allowed("theme"));
        assert_eq!(m.value("revision"), 0);
    }

    #[test]
    fn preserve_whole_dto_and_wait_for_ack() {
        let mut m = SettingsModel::default();
        let mut expected = settings();
        m.load(&hello("windows"), &expected, false);
        m.set("defaultConnections", 12.into());
        refresh(&mut m, &expected);
        expected["defaultConnections"] = 12.into();
        assert_eq!(
            m.take_request().unwrap(),
            (
                "settings.update".into(),
                json!({"expectedRevision":0,"settings":expected})
            )
        );
        assert!(m.take_request().is_none());
        expected["revision"] = 1.into();
        m.reply("settings.changed", &expected);
        m.set("theme", "Light".into());
        assert!(m.busy() && m.dirty() && m.save().is_err());
        m.reply("settings.result", &json!({"ok":true,"settings":expected}));
        assert!(!m.busy() && !m.dirty());
        assert_eq!(m.value("revision"), 1);
    }

    #[test]
    fn refusal_never_rebases_edits() {
        let mut m = SettingsModel::default();
        m.load(&hello("windows"), &settings(), false);
        m.set("defaultConnections", 33.into());
        assert!(m.save().is_err() && !m.busy());
        m.set("defaultConnections", 12.into());
        refresh(&mut m, &settings());
        m.take_request().unwrap();
        let mut newer = settings();
        newer["revision"] = 9.into();
        m.reply(
            "settings.result",
            &json!({"ok":false,"error":"Conflict","settings":newer}),
        );
        assert_eq!(m.error(), "Conflict");
        assert!(m.dirty() && m.save().is_err());
        m.discard();
        assert_eq!(m.value("revision"), 9);
    }

    #[test]
    fn fresh_read_preserves_remembered_data_and_uses_fresh_revision() {
        for revision in [0, 7] {
            let mut m = SettingsModel::default();
            let mut fresh = settings();
            m.load(&hello("windows"), &fresh, false);
            m.set("theme", "Light".into());
            fresh["revision"] = revision.into();
            fresh["categoryFolders"] = json!({"music":"D:/music"});
            fresh["customCategories"] = json!([{"id":"1234567890abcdef1234567890abcdef","destinationDirectory":"D:/custom"}]);
            fresh["lastDestinationDirectory"] = "D:/latest".into();
            fresh["recentUrls"] = json!(["https://example.org/new"]);
            refresh(&mut m, &fresh);
            fresh["theme"] = "Light".into();
            assert_eq!(
                m.take_request().unwrap().1,
                json!({"expectedRevision":revision,"settings":fresh})
            );
        }
    }

    #[test]
    fn equal_revision_pushes_rebase_before_dispatch_and_conflicts_cancel() {
        let mut m = SettingsModel::default();
        let mut live = settings();
        m.load(&hello("windows"), &live, false);
        live["recentUrls"] = json!(["new"]);
        m.reply("settings.changed", &live);
        assert_eq!(m.value("recentUrls"), &live["recentUrls"]);
        m.set("theme", "Light".into());
        live["lastDestinationDirectory"] = "D:/latest".into();
        m.reply("settings.changed", &live);
        assert!(m.dirty());
        refresh(&mut m, &live);
        live["recentUrls"] = json!(["newer"]);
        m.reply("settings.changed", &live);
        assert_eq!(
            m.take_request().unwrap().1["settings"]["recentUrls"],
            live["recentUrls"]
        );

        let mut m = SettingsModel::default();
        m.load(&hello("windows"), &live, false);
        m.set("categoryFolders", json!({"music":"D:/edited"}));
        live["categoryFolders"] = json!({"music":"D:/remembered"});
        refresh(&mut m, &live);
        assert!(!m.busy() && m.dirty() && m.take_request().is_none());
        assert!(m.error().contains("categoryFolders"));
        m.discard();
        assert_eq!(m.value("categoryFolders"), &live["categoryFolders"]);
    }

    #[test]
    fn matching_and_conflicting_pushes_cannot_retire_a_pending_get() {
        for theme in ["Light", "Dark"] {
            let mut m = SettingsModel::default();
            let mut live = settings();
            live["theme"] = json!("System");
            m.load(&hello("windows"), &live, false);
            m.set("theme", "Light".into());
            m.save().unwrap();
            live["theme"] = json!(theme);
            m.reply("settings.changed", &live);
            assert!(m.busy());
            assert!(m.take_request().is_none());
            m.reply("settings.result", &json!({"ok":true,"settings":live}));
            assert!(!m.busy());
            assert!(m.take_request().is_none());
            assert_eq!(m.error().is_empty(), theme == "Light");
        }
    }

    #[test]
    fn push_racing_read_and_switch_after_read_cannot_write_stale_data() {
        let mut m = SettingsModel::default();
        let mut live = settings();
        m.load(&hello("windows"), &live, false);
        m.set("theme", "Light".into());
        m.save().unwrap();
        live["recentUrls"] = json!(["new"]);
        m.reply("settings.changed", &live);
        m.reply("settings.result", &json!({"ok":true,"settings":settings()}));
        assert!(!m.busy() && m.dirty() && m.take_request().is_none());
        refresh(&mut m, &live);
        m.load(&hello("server"), &settings(), true);
        assert!(m.take_request().is_none() && !m.busy());
    }

    #[test]
    fn blank_login_password_keeps_only_an_unchanged_saved_identity() {
        let old = settings()["siteLogins"].clone();
        let mut rows = old.clone();
        rows[0]["site"] = " EXAMPLE.ORG ".into();
        rows[0]["password"] = "".into();
        rows.as_array_mut().unwrap().push(json!({
            "id":Uuid::new_v4().to_string(),"site":"other.example","username":"two"
        }));
        assert!(validate_logins(&old, &rows).is_ok());

        let mut edited = rows.clone();
        edited[1]["username"] = "three".into();
        assert!(validate_logins(&rows, &edited).is_ok());
        edited[0]["username"] = "One".into();
        edited[0]["hasPassword"] = false.into();
        assert!(validate_logins(&rows, &edited).is_err());
        edited[0]["password"] = "replacement".into();
        assert!(validate_logins(&rows, &edited).is_ok());
    }

    #[test]
    fn torrent_proxy_is_rechecked_after_concurrent_proxy_change() {
        let mut h = hello("desktop");
        h["capabilities"]
            .as_array_mut()
            .unwrap()
            .push("torrents".into());
        let mut m = SettingsModel::default();
        m.load(&h, &settings(), false);
        m.set("torrentUseProxy", true.into());
        let mut fresh = settings();
        fresh["revision"] = 1.into();
        fresh["proxy"] = json!({"mode":"system"});
        refresh(&mut m, &fresh);
        assert!(m.take_request().is_none());
        assert!(m.error.contains("system proxy"));
    }

    #[test]
    fn proxy_requires_supported_scheme_host_and_explicit_valid_port() {
        for address in [
            "proxy.example:99999",
            "proxy.example:0",
            "proxy.example",
            "host:-1",
            "host:+80",
            "http://:80",
            "http:///host:80",
            "ftp://host:80",
            "host:80/path",
            "http://user@host:80",
            "host..name:80",
            "127.0.0.999:80",
            "::1:80",
            "[oops]:80",
            "http://https://host:80",
        ] {
            let proxy = json!({"mode":"manual","address":address});
            assert!(validate_proxy(&Value::Null, &proxy).is_err(), "{address}");
        }
        for address in [
            "proxy.example:1",
            "HTTPS://host:65535",
            "http://127.0.0.1:80/",
            "socks4://host:1080",
            "socks4a://host:1080",
            "socks5://[::1]:1080",
        ] {
            assert!(proxy_address(address), "{address}");
        }
    }

    #[test]
    fn category_deletions_are_explicit_and_only_for_original_ids() {
        let id = "1234567890abcdef1234567890abcdef";
        let mut original = settings();
        original["customCategories"] = json!([{"id":id,"name":"Music","extensions":["flac"]}]);
        original["deleteCategoryIds"] = json!([]);
        let mut m = SettingsModel::default();
        m.load(&hello("windows"), &original, false);
        m.set("deleteCategoryIds", json!([id]));
        assert!(m.save().is_err());
        m.set("customCategories", json!([]));
        m.set(
            "deleteCategoryIds",
            json!(["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"]),
        );
        assert!(m.save().is_err());
        m.set("deleteCategoryIds", json!([]));
        assert!(m.save().is_err());
        m.set("deleteCategoryIds", json!([id]));
        for bad in [
            "custom-1234567890abcdef1234567890abcdef",
            "1234567890abcdef1234567890abcdeg",
            "short",
        ] {
            m.set(
                "customCategories",
                json!([{"id":bad,"name":"New","extensions":[]}]),
            );
            assert!(m.save().is_err());
        }
        m.set("customCategories", json!([]));
        refresh(&mut m, &original);
        assert_eq!(
            m.take_request().unwrap().1["settings"]["deleteCategoryIds"],
            json!([id])
        );
    }

    #[test]
    fn clear_torrent_folder_sends_explicit_empty_string() {
        let mut m = SettingsModel::default();
        let mut h = hello("windows");
        h["capabilities"]
            .as_array_mut()
            .unwrap()
            .push("torrents".into());
        let mut s = settings();
        s["torrentCategoryFoldersRoot"] = "D:/torrents".into();
        m.load(&h, &s, false);
        m.set("torrentCategoryFoldersRoot", Value::Null);
        refresh(&mut m, &s);
        assert_eq!(
            m.take_request().unwrap().1["settings"]["torrentCategoryFoldersRoot"],
            ""
        );
    }

    #[test]
    fn favorites_match_target_path_rules_and_limit() {
        let mut m = SettingsModel::default();
        m.load(&hello("windows"), &settings(), false);
        m.set(
            "favoriteFolders",
            json!([{"name":"","path":" C:\\Downloads\\"},{"name":"copy","path":"c:\\downloads/"}]),
        );
        assert!(m.save().is_err());
        let mut rows: Vec<_> = (0..51)
            .map(|i| json!({"name":"","path":format!("D:/{i}")}))
            .collect();
        m.set("favoriteFolders", Value::Array(rows.clone()));
        assert!(m.save().is_err());
        rows.pop();
        m.set("favoriteFolders", Value::Array(rows));
        assert!(m.save().is_ok());
        let distinct = json!([{"name":"","path":"/a/"},{"name":"","path":"/A"}]);
        assert!(validate_favorites(&distinct, false).is_ok());
        assert!(validate_favorites(&distinct, true).is_err());
    }

    #[test]
    fn external_change_requires_discard_and_restores_latest_snapshot() {
        let mut m = SettingsModel::default();
        m.load(&hello("windows"), &settings(), false);
        m.set("globalSpeedLimitBytesPerSecond", 123.into());
        m.set("globalSpeedLimitBytesPerSecond", Value::Null);
        assert!(!m.dirty());
        m.set("defaultConnections", 11.into());
        let mut newer = settings();
        newer["revision"] = 2.into();
        newer["defaultConnections"] = 6.into();
        m.reply("settings.changed", &newer);
        assert_eq!(m.value("defaultConnections"), 11);
        assert!(m.save().is_err());
        m.discard();
        assert_eq!(m.value("defaultConnections"), 6);
        assert!(!m.dirty());
    }

    #[test]
    fn scope_and_secret_guards() {
        let mut m = SettingsModel::default();
        m.load(&json!({"capabilities":["settings"]}), &settings(), false);
        assert!(!m.allowed("theme"));
        m.load(&hello("windows"), &settings(), true);
        assert!(m.allowed("defaultConnections") && !m.allowed("proxy"));
        m.load(&hello("server"), &settings(), true);
        assert!(
            !m.allowed("theme") && !m.allowed("postDownloadCommand") && !m.allowed("torrentRoute")
        );
        let mut proxy = m.value("proxy").clone();
        proxy["username"] = "different".into();
        m.set("proxy", proxy.clone());
        assert!(m.save().is_err());
        proxy["clearPassword"] = true.into();
        m.set("proxy", proxy);
        let mut logins = m.value("siteLogins").clone();
        logins[0]["site"] = "other.example".into();
        m.set("siteLogins", logins.clone());
        assert!(m.save().is_err());
        logins[0]["password"] = "replacement".into();
        m.set("siteLogins", logins);
        assert!(m.save().is_ok());
    }
}

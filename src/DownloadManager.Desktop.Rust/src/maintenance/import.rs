use super::*;

impl Maintenance {
    pub(super) fn preview(&mut self, rows: Vec<Value>) {
        if rows.is_empty() {
            return self.finish(IMPORT, "The file has no downloads.");
        }
        self.total = rows.len();
        self.entries = rows;
        if self.remote && self.entries.iter().any(|e| !list::is_torrent(e)) {
            self.send(
                "remote.account.get",
                json!({"refresh":false}),
                "remote.account.result",
            );
        } else {
            self.confirm_import(false)
        }
    }
    pub(super) fn confirm_import(&mut self, unreadable: bool) {
        let mut msg = format!(
            "Add {} downloads from this file?\n{}",
            self.total, self.path
        );
        if unreadable {
            msg += "\nA provider key could not be read. Its links may be added directly."
        }
        let mut targets = Vec::new();
        for e in &self.entries {
            if e["conflictPolicy"] == "overwrite" {
                let dir = e["destinationDirectory"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .unwrap_or("Default folder");
                let name = e["fileName"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .unwrap_or("Name from server");
                targets.push(format!("{dir}  ·  {name}"));
            }
        }
        if !targets.is_empty() {
            msg = format!(
                "{} download(s) can overwrite existing files. Only continue if you trust this list.\n\n{msg}\n\n{}",
                targets.len(),
                targets.join("\n")
            );
        }
        self.show(View::Import, "Import downloads?", msg);
    }
    pub(super) fn failure(&mut self, n: usize, why: &str) {
        self.failed += n;
        if self.first_error.is_empty() {
            self.first_error = why.into()
        }
    }
    pub(super) fn prepare(&mut self) {
        let mut torrents = Vec::new();
        let mut seen = HashSet::new();
        for e in std::mem::take(&mut self.entries) {
            let url = text(&e, "url");
            if list::is_torrent(&e) {
                torrents.push(e)
            } else if !list::web(url) {
                let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
                self.failure(
                    1,
                    if matches!(scheme.as_str(), "ftp" | "ftps") {
                        "FTP addresses aren't supported."
                    } else {
                        "Invalid download URL."
                    },
                );
            } else {
                if self.remote && seen.insert(url.to_owned()) {
                    self.classify.push_back(url.to_owned());
                }
                self.direct.push_back(e);
            }
        }
        self.chunks = list::chunks(torrents);
        self.advance();
    }
    fn summary(&self) -> String {
        let mut msg = format!("Added {} of {} downloads.", self.added, self.total);
        if self.failed > 0 {
            msg += &format!(" {} failed. {}", self.failed, self.first_error)
        }
        if self.skipped > 0 {
            msg += &format!("\n{} torrent(s) skipped. {}", self.skipped, self.reason)
        }
        if self.omitted > 0 {
            msg += &format!("\n{} entries not added.", self.omitted)
        }
        msg
    }
    pub(super) fn advance(&mut self) {
        if let Some(url) = self.classify.front() {
            return self.send(
                "remote.classify",
                json!({"text":url,"withFiles":false}),
                "remote.classifyResult",
            );
        }
        if let Some(page) = self.chunks.pop_front() {
            self.sent = page.len();
            return self.send(
                "torrent.import",
                json!({"entries":page}),
                "torrent.importResult",
            );
        }
        if let Some(entry) = self.direct.pop_front() {
            return self.send("job.add", list::add(&entry), "job.addResult");
        }
        if let Some((url, provider)) = self.review.front() {
            let host = url
                .split_once("://")
                .map(|(_, s)| s.split(['/', '?', '#']).next().unwrap_or(""))
                .unwrap_or("");
            let hint = if *provider {
                "Send this address to your provider?"
            } else {
                "Could not classify this address. Add it directly?"
            };
            self.show(View::Review(*provider),"Review imported link",format!("{}\n\n{hint}\n{host}  ·  {} remaining\n\nSaved names, folders and checksums don’t carry over. The download will be added for later.",self.summary(),self.review.len()));
        } else {
            self.finish(IMPORT, self.summary())
        }
    }
}

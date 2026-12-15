use super::*;
use device_read::DeviceRead;
use device_write::DeviceWrite;
use uuid::Uuid;

#[cfg(test)]
mod tests;

enum Direction {
    Receive(DeviceRead),
    Send(DeviceWrite),
}
pub(super) struct Transfer {
    direction: Direction,
    remote: Value,
    folder: String,
    listing: String,
    pending: Option<Uuid>,
    read_id: Option<String>,
    retired: bool,
}

impl Sites {
    pub fn track_read(&mut self, id: &str) {
        if let Some(t) = self.device.as_mut() {
            t.read_id = Some(id.to_owned());
        }
    }
    pub fn current_read(&self, id: &str) -> bool {
        self.device.as_ref().and_then(|t| t.read_id.as_deref()) == Some(id)
    }
    fn device_ready(&self) -> bool {
        self.managed()
            && self.enabled()
            && self.remote.ready
            && !self.remote.listing.is_empty()
            && !self.id().is_empty()
    }
    pub(super) fn can_receive_device(&self) -> bool {
        self.device_ready()
            && self.site["deviceReadListingGuard"] == true
            && self.remote.picked.len() == 1
            && self
                .remote
                .picked
                .first()
                .and_then(|&i| self.remote.items.get(i))
                .is_some_and(|v| !folder(v) && leaf(name(v)) && v["size"].is_u64())
    }
    pub(super) fn device_limit(&self) -> u64 {
        if !self.device_ready()
            || self.hello["readOnly"] == true
            || self.site["readOnly"] == true
            || self.site["kind"] != "s3"
            || self.remote.path == "/"
        {
            return 0;
        }
        self.site["deviceCreateLimitBytes"]
            .as_u64()
            .unwrap_or(0)
            .min(1024 * 1024)
    }
    fn review_device(&mut self, direction: Direction, local: &std::path::Path) {
        let (title, action, file, bytes) = match &direction {
            Direction::Receive(rx) => (
                "Save to this PC?",
                "Save",
                rx.destination()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                rx.progress().1,
            ),
            Direction::Send(tx) => (
                "Upload from this PC?",
                "Upload",
                tx.name().to_owned(),
                tx.size(),
            ),
        };
        self.ask(
            title,
            vec![
                self.machine(),
                format!("Remote: {} · {}", name(&self.site), endpoint(&self.site)),
                join(&self.remote.path, &file),
                format!("This PC: {}", local.display()),
                format!("{bytes} bytes · Never replace an existing file."),
            ],
            action,
            "deviceReview",
            Value::Null,
        );
        self.device = Some(Transfer {
            direction,
            remote: identity(&self.site),
            folder: self.remote.path.clone(),
            listing: self.remote.listing.clone(),
            pending: None,
            read_id: None,
            retired: false,
        });
    }
    pub(super) fn review_device_files(&mut self, files: &[std::path::PathBuf]) {
        let limit = self.device_limit();
        if files.len() != 1 || limit == 0 {
            self.notice =
                "Choose one file for a destination that supports protected uploads.".into();
            return;
        }
        match DeviceWrite::prepare(&files[0], limit) {
            Ok(tx) => self.review_device(Direction::Send(tx), &files[0]),
            Err(_) => self.notice = format!("Choose a regular file of at most {limit} bytes."),
        }
    }
    pub(super) fn device_action(&mut self, id: &str) -> bool {
        if self.device.is_none() {
            if self.modal() || self.pending.is_some() || !self.queue.is_empty() {
                return false;
            }
            match id {
                "deviceRead" if self.can_receive_device() => {
                    let Some(folder) = mdshared_ui::platform::pick_folder(None) else {
                        return true;
                    };
                    let item = &self.remote.items[*self.remote.picked.first().unwrap()];
                    let path = join(&self.remote.path, name(item));
                    match DeviceRead::review(
                        self.id(),
                        &path,
                        item["size"].as_u64().unwrap(),
                        &folder,
                    ) {
                        Ok(rx) => {
                            let destination = rx.destination().to_owned();
                            self.review_device(Direction::Receive(rx), &destination);
                        }
                        Err(_) => self.notice =
                            "Choose a local folder without links or an existing file of that name."
                                .into(),
                    }
                }
                "deviceWrite" if self.device_limit() > 0 => {
                    let files = mdshared_ui::platform::pick_files(None, "All files", &["*"]);
                    if files.is_empty() {
                        return true;
                    }
                    self.review_device_files(&files);
                }
                _ => return false,
            }
            return true;
        }
        if matches!(id, "prev" | "forward") {
            return false;
        }
        if self.dialog == Dialog::Confirm {
            if id == "cancel" {
                self.reset_dialog();
                return true;
            }
            if id != "confirm" || self.page != self.last_page || self.pending.is_some() {
                return true;
            }
            let tx = self.device.as_ref().unwrap();
            let valid = tx.remote == identity(&self.site)
                && tx.folder == self.remote.path
                && tx.listing == self.remote.listing
                && match &tx.direction {
                    Direction::Receive(_) => self.can_receive_device(),
                    Direction::Send(file) => {
                        self.device_limit() > 0 && file.size() <= self.device_limit()
                    }
                };
            if !valid {
                self.reset_dialog();
                self.notice = "Destination changed. Refresh and review again.".into();
                return true;
            }
            if let Direction::Send(file) = &mut self.device.as_mut().unwrap().direction
                && !file.start(&self.site, &self.remote.path, &self.remote.listing)
            {
                self.reset_dialog();
                self.notice = "The upload destination is no longer available.".into();
                return true;
            }
            self.ask("Transferring…", vec![self.machine()], "", "", Value::Null);
            self.advance_device();
        } else if id == "cancel" {
            match &mut self.device.as_mut().unwrap().direction {
                Direction::Receive(rx) => {
                    rx.cancel();
                    if self
                        .pending
                        .as_ref()
                        .is_some_and(|(k, _)| k == "sites.device.read")
                    {
                        self.pending = None;
                        self.device.as_mut().unwrap().read_id = None;
                    }
                }
                Direction::Send(tx) => tx.cancel(),
            }
            if let Some(c) = self.confirm.as_mut() {
                c.lines = vec!["Stopping… A final upload already sent may still finish.".into()];
            }
            if self.pending.is_none() {
                self.advance_device();
            }
        }
        true
    }
    /// The account changed on the same connection. While true, keep the
    /// transfer dialog, pending correlation and cleanup queue through reset.
    pub(super) fn retire_device(&mut self) -> bool {
        let Some(t) = self.device.as_mut() else {
            return false;
        };
        if self.dialog == Dialog::Confirm {
            return false; // Unconfirmed review: ordinary reset drops it.
        }
        t.retired = true;
        self.queue.retain(|(k, _)| k == "sites.device.close");
        // A staged command has a transfer token but no envelope yet. Don't
        // send it to the changed account or wait for a reply that cannot come.
        if self.pending.is_none() && self.queue.is_empty() && t.pending.is_some() {
            self.device_reply("error", &Value::Null);
        } else {
            // Retire reads immediately; drain outstanding opens and writes
            // so we can close a late stream or report a final PUT accurately.
            self.device_action("cancel");
        }
        self.device.is_some()
    }
    pub(super) fn device_reply(&mut self, kind: &str, body: &Value) {
        let Some(t) = self.device.as_mut() else {
            return;
        };
        let Some(token) = t.pending.take() else {
            return;
        };
        t.read_id = None;
        // A correlated failure consumes this step too. Only the transfer
        // knows whether a stream still needs closing or a PUT may have run.
        match &mut t.direction {
            Direction::Receive(rx) => rx.reply(token, kind, body),
            Direction::Send(tx) => tx.reply(token, kind, body),
        };
        self.advance_device();
    }
    /// After a failed request, drain only cleanup on the originating connection.
    /// Disconnect drops Sites instead; never carry the close to another Host.
    pub fn take_device_close(&mut self) -> Option<Command> {
        if self.device.is_some()
            && self
                .queue
                .front()
                .is_some_and(|(k, _)| k == "sites.device.close")
        {
            self.next_command()
        } else {
            None
        }
    }
    fn advance_device(&mut self) {
        let Some(t) = self.device.as_mut() else {
            return;
        };
        let (next, outcome, upload) = match &mut t.direction {
            Direction::Receive(rx) => {
                let (done, total) = rx.progress();
                if let Some(c) = self.confirm.as_mut() {
                    c.lines = vec![
                        format!("Received {done} of {total} bytes"),
                        rx.destination().display().to_string(),
                    ];
                }
                (rx.next_command(), rx.outcome(), false)
            }
            Direction::Send(tx) => (tx.command(), tx.outcome(), true),
        };
        if let Some((token, k, mut body)) = next {
            if k == "sites.device.readOpen" {
                body["listing"] = json!(t.listing);
            }
            t.pending = Some(token);
            self.push(&k, body);
        } else if let Some(result) = outcome {
            let retired = t.retired;
            self.reset_dialog();
            self.notice = match result {
                Ok(()) if upload => "Uploaded from this PC.",
                Ok(()) => "Saved to this PC.",
                Err(e) => e,
            }
            .into();
            if retired {
                self.notice
                    .push_str(" Remote changed. Reopen it before continuing.");
            } else if upload && result.is_ok() {
                self.refresh();
            }
        }
    }
}

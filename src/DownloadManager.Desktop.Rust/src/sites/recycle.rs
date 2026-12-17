//! This PC only. No delete request or file identity crosses the Host boundary.
use super::*;
#[cfg(windows)]
use std::path::PathBuf;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(super) use self::windows::listing;

#[cfg(windows)]
const STALE: &str = "Local selection changed or is inaccessible. Refresh This PC and review again.";
#[cfg(windows)]
const UNSAFE: &str =
    "Choose ordinary files or folders on a local drive, without links or junctions.";
#[cfg(windows)]
const REVIEW: &str = "localDeleteReview";
#[cfg(windows)]
type Check<T> = Result<T, &'static str>;

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Recycle,
    Permanent,
}

#[cfg(windows)]
#[derive(PartialEq)]
struct Selection {
    site: Value,
    parent: PathBuf,
    rows: Vec<Value>,
}

#[cfg(windows)]
pub(super) struct Plan {
    mode: Mode,
    selection: Selection,
    tree: Vec<Entry>,
}

#[cfg(windows)]
#[derive(Clone, PartialEq)]
struct Entry {
    path: PathBuf,
    id: Value,
    directory: bool,
}

#[cfg(windows)]
struct Origin {
    site: Value,
    parent: PathBuf,
}

#[cfg(windows)]
enum Worker {
    Review(mpsc::Receiver<Check<Plan>>),
    Confirmed {
        origin: Option<Origin>,
        result: mpsc::Receiver<Check<()>>,
    },
}

#[derive(Default)]
pub(super) struct Recycle {
    pub(super) list_focus: bool,
    #[cfg(windows)]
    worker: Option<Worker>,
    #[cfg(windows)]
    review: Option<Plan>,
    #[cfg(windows)]
    pub(super) checking: Option<(Plan, std::os::windows::io::OwnedHandle)>,
    #[cfg(windows)]
    notice: Option<&'static str>,
}

#[cfg(windows)]
fn retired(batch: &Value) -> bool {
    text(batch, "state") == "canceled"
        || (text(batch, "state") == "done"
            && batch["filesStopped"].as_u64().unwrap_or_default() == 0
            && batch["filesFailed"].as_u64().unwrap_or_default() == 0)
}

#[cfg(windows)]
impl Recycle {
    pub(super) fn detach_host(&mut self) {
        if let Some(Worker::Confirmed { origin, .. }) = &mut self.worker {
            *origin = None;
        }
    }
}

#[cfg(windows)]
fn start<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> mpsc::Receiver<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(job());
    });
    rx
}

#[cfg(not(windows))]
impl Sites {
    pub(crate) fn recycle_pending(&self) -> bool {
        false
    }

    pub(crate) fn take_recycle_notice(&mut self) -> Option<&'static str> {
        None
    }

    pub(crate) fn poll_recycle(&mut self) -> bool {
        false
    }

    pub(super) fn cancel_recycle_review(&mut self) {
        self.recycle.list_focus = false;
    }

    pub(super) fn can_delete_local(&self) -> bool {
        // A Host reservation must cover the move to Trash before this can be offered.
        false
    }

    pub(super) fn recycle_action(&mut self, id: &str) -> bool {
        matches!(id, "localDelete" | "localPermanent" | "localDeleteReview")
    }
}

#[cfg(windows)]
impl Sites {
    pub(crate) fn recycle_pending(&self) -> bool {
        self.recycle.worker.is_some()
    }

    pub(crate) fn take_recycle_notice(&mut self) -> Option<&'static str> {
        self.recycle.notice.take()
    }

    pub(super) fn cancel_recycle_review(&mut self) {
        self.recycle.list_focus = false;
        self.recycle.review = None;
        self.recycle.checking = None;
        if matches!(self.recycle.worker, Some(Worker::Review(_))) {
            self.recycle.worker = None;
        }
    }

    pub(super) fn can_delete_local(&self) -> bool {
        self.visible
            && !self.id().is_empty()
            && self.enabled()
            && self.two
            && self.local_allowed()
            && !self.has_second()
            && self.local.ready
            && self.local_rx.is_none()
            && !self.local_follow_pending()
            && !self.recycle_pending()
            && !self.local.picked.is_empty()
            && self.recycle.checking.is_none()
            && self.local.picked.iter().all(|&i| {
                self.local
                    .items
                    .get(i)
                    .is_some_and(|v| !v["localId"].is_null())
            })
    }

    // Re-evaluated both before the review and on confirmation. A transfer
    // can choose a different final name on conflict, so protect its folder.
    // The final snapshot is taken under the Host reservation held through removal.
    fn overlaps_transfer(&self) -> bool {
        let normalize = |path: &str| PathBuf::from(path.replace('/', "\\").to_uppercase());
        let here = normalize(&self.local.path);
        self.transfers.iter().any(|batch| {
            let local = text(batch, "localFolder");
            if local.is_empty() || retired(batch) || text(batch, "direction") == "between" {
                return false;
            }
            let active = normalize(local);
            if here.starts_with(&active) {
                return true;
            }
            let Ok(rest) = active.strip_prefix(&here) else {
                return false;
            };
            let child = rest.iter().next();
            self.local.picked.iter().any(|i| {
                self.local
                    .items
                    .get(*i)
                    .is_some_and(|v| Some(std::ffi::OsStr::new(&name(v).to_uppercase())) == child)
            })
        })
    }

    fn local_selection(&self) -> Option<Selection> {
        (self.can_delete_local() && !self.overlaps_transfer()).then(|| Selection {
            site: identity(&self.site),
            parent: self.local.path.clone().into(),
            rows: self
                .local
                .picked
                .iter()
                .map(|&i| self.local.items[i].clone())
                .collect(),
        })
    }

    pub(super) fn recycle_action(&mut self, id: &str) -> bool {
        if self.modal() {
            if id != "confirm" || !self.confirm.as_ref().is_some_and(|c| c.cmd.0 == REVIEW) {
                return false;
            }
            if self.dialog != Dialog::Confirm || self.page != self.last_page {
                return true;
            }
            let plan = self.recycle.review.take();
            self.reset_dialog();
            if let Some(plan) = plan
                && self.local_selection().as_ref() == Some(&plan.selection)
            {
                if self.pending.is_some() || !self.queue.is_empty() {
                    self.notice = STALE.into();
                } else {
                    #[cfg(not(test))]
                    let pipe = crate::ipc::local_pipe();
                    #[cfg(test)]
                    let pipe: std::io::Result<_> = Ok(format!(
                        r"\\.\pipe\DownloadManager-{:016x}",
                        uuid::Uuid::new_v4().as_u128() as u64
                    ));
                    let Ok(reservation) =
                        pipe.and_then(|p| crate::activation::events::reserve_local_removal(&p))
                    else {
                        self.notice =
                            "Could not reserve local files. Wait and review again.".into();
                        return true;
                    };
                    self.notice = "Checking active transfers…".into();
                    self.recycle.checking = Some((plan, reservation));
                    self.push("sites.transfer.list", json!({}));
                }
            } else {
                self.notice = STALE.into();
            }
            return true;
        }
        let mode = match id {
            "localDelete" => Mode::Recycle,
            "localPermanent" => Mode::Permanent,
            _ => return false,
        };
        if self.overlaps_transfer() {
            self.notice = "A transfer uses this folder. Finish or clear the batch first.".into();
        } else if let Some(selection) = self.local_selection() {
            self.notice = "Checking local selection…".into();
            self.recycle.worker = Some(Worker::Review(start(move || {
                Plan::prepare(selection, mode)
            })));
        } else {
            self.notice = STALE.into();
        }
        true
    }

    pub(super) fn confirmed_transfer_check(
        &mut self,
        command: &str,
        kind: &str,
        body: &Value,
    ) -> bool {
        let Some((plan, reservation)) = self.recycle.checking.take() else {
            return false;
        };
        if body["localRemovalReady"] != true {
            self.notice = "The Host could not reserve local files. Finish transfers or update the Host, then review again.".into();
            return true;
        }
        if command != "sites.transfer.list"
            || kind != "sites.transfer.listResult"
            || body["ok"] == false
            || !body["transfers"].as_array().is_some_and(|ts| {
                ts.iter().all(|t| {
                    retired(t)
                        || text(t, "direction") == "between"
                        || !text(t, "localFolder").is_empty()
                })
            })
            || self.modal()
            || !self.queue.is_empty()
            || self.local_selection().as_ref() != Some(&plan.selection)
        {
            self.notice = "Could not verify active transfers. Refresh and review again.".into();
            return true;
        }
        self.update_transfers(body);
        if self.overlaps_transfer() {
            self.notice = "A transfer uses this folder. Finish or clear the batch first.".into();
            return true;
        }
        let batches = self.transfers.clone();
        self.notice = "Updating This PC…".into();
        self.recycle.worker = Some(Worker::Confirmed {
            origin: Some(Origin {
                site: plan.selection.site.clone(),
                parent: plan.selection.parent.clone(),
            }),
            result: start(move || {
                let _reservation = reservation;
                plan.check_transfers(&batches)?;
                plan.execute()
            }),
        });
        true
    }

    pub(crate) fn poll_recycle(&mut self) -> bool {
        const INTERRUPTED: &str = "Local operation interrupted. Refresh This PC.";
        let Some(worker) = &self.recycle.worker else {
            return false;
        };
        let result = match worker {
            Worker::Review(rx) => match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => Err(INTERRUPTED),
            },
            Worker::Confirmed { origin, result } => {
                let same_site = self.visible
                    && self.enabled()
                    && !self.id().is_empty()
                    && self.local_allowed()
                    && self.two
                    && !self.has_second()
                    && origin
                        .as_ref()
                        .is_some_and(|origin| origin.site == identity(&self.site));
                // Let a listing in flight settle so it cannot publish pre-delete rows
                // after the operation releases its guard, or steal a pending navigation.
                if same_site && (self.local_rx.is_some() || self.local_follow_pending()) {
                    return false;
                }
                let message = match result.try_recv() {
                    Ok(result) => result.err().unwrap_or("This PC updated."),
                    Err(mpsc::TryRecvError::Empty) => return false,
                    Err(mpsc::TryRecvError::Disconnected) => INTERRUPTED,
                };
                let same_folder = same_site
                    && origin
                        .as_ref()
                        .is_some_and(|origin| Path::new(&self.local.path) == origin.parent);
                self.recycle.worker = None;
                if same_folder {
                    self.read_local(&self.local.path.clone());
                    self.notice = message.into();
                } else {
                    self.recycle.notice = Some(message);
                }
                return true;
            }
        };
        self.recycle.worker = None;
        match result {
            Ok(plan) => {
                if self.modal()
                    || self.pending.is_some()
                    || self.local_selection().as_ref() != Some(&plan.selection)
                {
                    self.notice = STALE.into();
                    return true;
                }
                let (title, label) = match plan.mode {
                    Mode::Recycle => ("Move to Recycle Bin?", "Recycle"),
                    Mode::Permanent => (
                        "Permanently delete from This PC? No undo.",
                        "Delete forever",
                    ),
                };
                let mut lines = vec![format!(
                    "This PC only · {} items including folder contents.",
                    plan.tree.len()
                )];
                lines.extend(
                    plan.selection
                        .rows
                        .iter()
                        .map(|v| text(v, "path").to_owned()),
                );
                self.notice.clear();
                self.ask(title, lines, label, REVIEW, Value::Null);
                self.recycle.review = Some(plan);
            }
            Err(msg) => self.notice = msg.into(),
        }
        true
    }
}

#[cfg(all(windows, test))]
mod tests;

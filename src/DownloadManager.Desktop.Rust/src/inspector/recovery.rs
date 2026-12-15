use super::{Dock, Rect, Semibold, Ui, Value, amount, mix, string};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Error,
    Warning,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Action {
    pub title: &'static str,
    pub id: &'static str,
    pub style: u8,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Card {
    pub tone: Tone,
    pub heading: String,
    pub detail: Option<String>,
    pub guidance: String,
    pub actions: Vec<Action>,
}

impl Card {
    pub(super) fn has_primary(&self) -> bool {
        self.actions.iter().any(|action| action.style == 1)
    }

    pub(super) fn action_ids(&self) -> Vec<&'static str> {
        self.actions.iter().map(|action| action.id).collect()
    }
}

pub(super) fn http_status(j: &Value) -> Option<u64> {
    j["failure"]["httpStatus"]
        .as_u64()
        .filter(|code| (100..600).contains(code))
}

pub(super) fn is_provider(j: &Value) -> bool {
    j["isRemote"] == true
        || !j["remoteSource"].is_null()
        || string(&j["url"])
            .get(..9)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("remote://"))
}

pub(super) fn can_refresh_url(j: &Value) -> bool {
    !j["torrent"].is_object() && !is_provider(j)
}

pub(super) fn is_permanent_failure(j: &Value) -> bool {
    matches!(
        string(&j["failure"]["kind"]),
        "unsupported" | "liveStream" | "drmProtected"
    )
}

pub(super) fn can_retry(j: &Value) -> bool {
    j["state"] == "failed"
        && j["isTerminal"] != true
        && j["canResume"] != false
        && !is_permanent_failure(j)
}

pub(super) fn is_disk_full_pause(j: &Value, status: &str) -> bool {
    status == "paused" && j["failure"]["kind"] == "diskFull"
}

pub(super) fn has_scheduled_queue_retry(j: &Value) -> bool {
    !string(&j["queueRetryAt"]).trim().is_empty()
}

pub(super) fn redact(s: &str) -> String {
    s.split_whitespace()
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            if word.contains("://") || lower.contains("magnet:") {
                "[link]"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn retry_wall_time(stamp: &str) -> Option<String> {
    let stamp = stamp.trim();
    let time = stamp.trim().get(11..19)?;
    let bytes = time.as_bytes();
    (bytes.len() == 8
        && bytes[2] == b':'
        && bytes[5] == b':'
        && [0, 1, 3, 4, 6, 7]
            .iter()
            .all(|&i| bytes[i].is_ascii_digit()))
    .then_some(())?;
    if stamp.ends_with('Z') {
        return Some(format!("{time} UTC"));
    }
    if let Some(zone) = stamp.get(stamp.len().saturating_sub(6)..)
        && zone.starts_with(['+', '-'])
        && zone.as_bytes()[3] == b':'
        && [1, 2, 4, 5]
            .iter()
            .all(|&i| zone.as_bytes()[i].is_ascii_digit())
    {
        return Some(format!("{time} UTC{zone}"));
    }
    Some(format!("{time} Host time"))
}

fn provider_name(j: &Value) -> &str {
    let name = string(&j["remoteProvider"]).trim();
    if name.is_empty() {
        "the provider"
    } else {
        name
    }
}

fn saved_label(j: &Value) -> Option<String> {
    let bytes = j["receivedBytes"].as_u64().filter(|&n| n > 0)?;
    Some(amount(bytes as f64))
}

fn resumable(j: &Value) -> bool {
    j["failure"]["isResumable"] != false && j["resumeSupported"] != false
}

fn clean_detail(raw: &str, heading: &str, code: Option<u64>) -> Option<String> {
    let cleaned = redact(raw);
    if cleaned.is_empty() || cleaned.eq_ignore_ascii_case(heading) {
        return None;
    }
    if code.is_some_and(|c| {
        cleaned.eq_ignore_ascii_case(&format!("HTTP {c}")) && heading.contains(&format!("HTTP {c}"))
    }) {
        return None;
    }
    Some(cleaned)
}

fn with_http_code(title: &str, code: Option<u64>) -> String {
    match code {
        Some(c) => format!("{title} (HTTP {c})"),
        None => title.into(),
    }
}

fn append_queue_retry(guidance: &mut String, j: &Value) {
    let scheduled = string(&j["queueRetryAt"]).trim();
    let count = j["queueRetryCount"].as_u64().unwrap_or(0);
    if !scheduled.is_empty() {
        let line = match (retry_wall_time(scheduled), count) {
            (Some(at), n) if n > 0 => {
                format!("Automatic queue retry scheduled for {at} (retry #{n}).")
            }
            (Some(at), _) => format!("Automatic queue retry scheduled for {at}."),
            (None, n) if n > 0 => format!("Automatic queue retry scheduled (retry #{n})."),
            (None, _) => "Automatic queue retry scheduled.".into(),
        };
        if !guidance.is_empty() {
            guidance.push(' ');
        }
        guidance.push_str(&line);
    } else if count > 0 {
        if !guidance.is_empty() {
            guidance.push(' ');
        }
        guidance.push_str(&format!(
            "{count} automatic queue retry attempt{} already ran.",
            if count == 1 { "" } else { "s" }
        ));
    }
}

fn retry_waiting_card(j: &Value) -> Card {
    let host = string(&j["waitingForHost"]).trim();
    let heading = if !host.is_empty() {
        format!("Waiting for {host}")
    } else {
        "Waiting to retry".into()
    };
    let status_note = redact(string(&j["statusNote"]));
    let failure_msg = redact(string(&j["failure"]["message"]));
    let detail = match (status_note.is_empty(), failure_msg.is_empty()) {
        (false, true) => Some(status_note),
        (true, false) => Some(failure_msg),
        (false, false) if status_note.eq_ignore_ascii_case(&failure_msg) => Some(status_note),
        (false, false) => Some(format!("{status_note} · {failure_msg}")),
        (true, true) => None,
    };
    let guidance = if !host.is_empty() {
        "Another download is using this host’s connection limit. Inbound will continue automatically when a slot opens.".into()
    } else if let Some(saved) = saved_label(j) {
        format!(
            "{saved} saved. Inbound will retry automatically after a short wait. Stop to pause retries."
        )
    } else {
        "Inbound will retry automatically after a short wait. Stop to pause retries.".into()
    };
    let mut actions = Vec::new();
    if j["canPause"] == true {
        actions.push(Action {
            title: "Stop",
            id: "inspector.stop",
            style: 0,
        });
    }
    Card {
        tone: Tone::Warning,
        heading,
        detail,
        guidance,
        actions,
    }
}

fn disk_full_pause_card(j: &Value, folder_disabled: bool) -> Card {
    let heading = "Paused · Disk full".to_owned();
    let detail = clean_detail(string(&j["failure"]["message"]), &heading, None);
    let mut actions = Vec::new();
    if j["canResume"] == true {
        actions.push(Action {
            title: "Resume",
            id: "inspector.resume",
            style: 1,
        });
    }
    if !folder_disabled {
        actions.push(Action {
            title: "Open Folder",
            id: "inspector.folder",
            style: 0,
        });
    }
    Card {
        tone: Tone::Warning,
        heading,
        detail,
        guidance: "Free space in the destination folder, then resume.".into(),
        actions,
    }
}

fn storage_card(
    j: &Value,
    kind: &str,
    folder_disabled: bool,
    retry_scheduled: bool,
    retryable_action: bool,
) -> Card {
    let (heading, base_guidance) = match kind {
        "diskFull" => (
            "Disk full".to_owned(),
            "Free space in the destination folder, then retry.",
        ),
        "permission" => (
            "Folder permission denied".to_owned(),
            "Check write access to the destination folder, then retry.",
        ),
        _ => (
            "Destination unavailable".to_owned(),
            "Reconnect the drive or make sure the save folder is available, then retry.",
        ),
    };
    let detail = clean_detail(string(&j["failure"]["message"]), &heading, None);
    let mut guidance = base_guidance.to_owned();
    append_queue_retry(&mut guidance, j);
    let mut actions = Vec::new();
    if retryable_action {
        actions.push(Action {
            title: if retry_scheduled {
                "Retry now"
            } else {
                "Retry"
            },
            id: "inspector.retry",
            style: 1,
        });
    }
    if !folder_disabled {
        actions.push(Action {
            title: "Open Folder",
            id: "inspector.folder",
            style: 0,
        });
    }
    if retry_scheduled && j["canPause"] == true {
        actions.push(Action {
            title: "Stop retry",
            id: "inspector.stop",
            style: 0,
        });
    }
    Card {
        tone: if retry_scheduled {
            Tone::Warning
        } else {
            Tone::Error
        },
        heading,
        detail,
        guidance,
        actions,
    }
}

fn failed_torrent_card(
    j: &Value,
    kind: &str,
    folder_disabled: bool,
    retry_scheduled: bool,
    retryable_action: bool,
) -> Card {
    if matches!(kind, "diskFull" | "permission" | "destinationUnavailable") {
        return storage_card(j, kind, folder_disabled, retry_scheduled, retryable_action);
    }
    let heading = "Torrent failed".to_owned();
    let detail = clean_detail(string(&j["failure"]["message"]), &heading, None);
    let mut guidance = if j["failure"]["isRetryable"] == false {
        "Fix the issue above before retrying. Automatic queue retries are disabled for this error."
            .into()
    } else if let Some(saved) = saved_label(j) {
        format!("{saved} saved. Retry to resume checking and downloading.")
    } else {
        "Retry to start this torrent again.".into()
    };
    append_queue_retry(&mut guidance, j);
    let mut actions = Vec::new();
    if retryable_action {
        actions.push(Action {
            title: if retry_scheduled {
                "Retry now"
            } else {
                "Retry"
            },
            id: "inspector.retry",
            style: 1,
        });
    }
    if retry_scheduled && j["canPause"] == true {
        actions.push(Action {
            title: "Stop retry",
            id: "inspector.stop",
            style: 0,
        });
    }
    Card {
        tone: if retry_scheduled {
            Tone::Warning
        } else {
            Tone::Error
        },
        heading,
        detail,
        guidance,
        actions,
    }
}

fn failed_provider_card(
    j: &Value,
    kind: &str,
    code: Option<u64>,
    retry_scheduled: bool,
    retryable_action: bool,
) -> Card {
    let provider = provider_name(j);
    let saved = saved_label(j);
    let (heading, mut guidance) = if kind == "unauthorized" {
        (
            format!("{provider} authorization failed"),
            format!("Check your {provider} account in Options, then retry."),
        )
    } else if kind == "notFound" {
        (
            format!("File unavailable on {provider}"),
            format!(
                "This item is no longer available on {provider}. Retry to check again or remove this download."
            ),
        )
    } else if kind == "expiredUrl" || matches!(code, Some(401 | 403 | 404 | 410)) {
        let guidance = if let Some(saved) = saved.as_deref().filter(|_| resumable(j)) {
            format!("{saved} saved. Retry to request a fresh link from {provider}.")
        } else {
            format!("Retry to request a fresh link from {provider}.")
        };
        (format!("{provider} download link expired"), guidance)
    } else if kind == "verificationFailed" {
        (
            "File verification failed".to_owned(),
            "Check the verification details and expected hash before downloading again.".into(),
        )
    } else if j["failure"]["isRetryable"] == true
        || matches!(kind, "network" | "timeout" | "dns" | "tls")
        || matches!(code, Some(408 | 429 | 500..=599))
    {
        let guidance = if let Some(saved) = saved.as_deref().filter(|_| resumable(j)) {
            format!(
                "This looks like a temporary error. {saved} saved — retry to resume from where it stopped."
            )
        } else {
            "This looks like a temporary error. Retry when the connection or service is ready."
                .into()
        };
        (
            with_http_code(&format!("{provider} temporary failure"), code),
            guidance,
        )
    } else {
        (
            with_http_code(&format!("{provider} download failed"), code),
            "Check the error details, then retry.".into(),
        )
    };
    let detail = clean_detail(string(&j["failure"]["message"]), &heading, code);
    append_queue_retry(&mut guidance, j);
    let mut actions = Vec::new();
    if retryable_action {
        actions.push(Action {
            title: if retry_scheduled {
                "Retry now"
            } else {
                "Retry"
            },
            id: "inspector.retry",
            style: 1,
        });
    }
    if retry_scheduled && j["canPause"] == true {
        actions.push(Action {
            title: "Stop retry",
            id: "inspector.stop",
            style: 0,
        });
    }
    Card {
        tone: if retry_scheduled {
            Tone::Warning
        } else {
            Tone::Error
        },
        heading,
        detail,
        guidance,
        actions,
    }
}

pub(super) fn plan(j: &Value, status: &str, folder_disabled: bool) -> Option<Card> {
    if status == "retryWaiting" {
        return Some(retry_waiting_card(j));
    }
    if is_disk_full_pause(j, status) {
        return Some(disk_full_pause_card(j, folder_disabled));
    }
    if status != "failed" {
        return None;
    }

    let kind = string(&j["failure"]["kind"]);
    let code = http_status(j);
    let retry_scheduled = has_scheduled_queue_retry(j);
    let retryable_action = can_retry(j);

    if is_permanent_failure(j) {
        let heading = match kind {
            "liveStream" => "Live streams aren’t supported",
            "drmProtected" => "Protected stream",
            _ => "Download not supported",
        }
        .to_owned();
        let detail = clean_detail(string(&j["failure"]["message"]), &heading, code);
        return Some(Card {
            tone: Tone::Error,
            heading,
            detail,
            guidance:
                "Retrying won’t recover this download. Remove it or add a direct file link instead."
                    .into(),
            actions: Vec::new(),
        });
    }

    if j["torrent"].is_object() {
        return Some(failed_torrent_card(
            j,
            kind,
            folder_disabled,
            retry_scheduled,
            retryable_action,
        ));
    }

    if matches!(kind, "diskFull" | "permission" | "destinationUnavailable") {
        return Some(storage_card(
            j,
            kind,
            folder_disabled,
            retry_scheduled,
            retryable_action,
        ));
    }

    if is_provider(j) {
        return Some(failed_provider_card(
            j,
            kind,
            code,
            retry_scheduled,
            retryable_action,
        ));
    }

    let refresh_ok = can_refresh_url(j);
    let saved = saved_label(j);
    let can_resume_saved = resumable(j);
    let raw_msg = string(&j["failure"]["message"]);
    let local_net_blocked = kind == "forbidden"
        && code.is_none()
        && raw_msg.to_ascii_lowercase().contains("local network");

    let link_failure = !local_net_blocked
        && (matches!(code, Some(401 | 403 | 404 | 410))
            || matches!(
                kind,
                "expiredUrl" | "unauthorized" | "forbidden" | "notFound"
            ));

    if link_failure {
        let heading = if kind == "expiredUrl" || code == Some(410) {
            with_http_code("Download link expired", code)
        } else if kind == "unauthorized" || matches!(code, Some(401 | 407)) {
            with_http_code("Authorization required", code)
        } else if kind == "notFound" || code == Some(404) {
            with_http_code("Download link not found", code)
        } else if code == Some(403) {
            "Download link expired or refused (HTTP 403)".into()
        } else {
            "Access refused".into()
        };
        let detail = clean_detail(raw_msg, &heading, code);
        let mut guidance = if let Some(saved) = saved.as_deref() {
            if can_resume_saved {
                format!(
                    "{saved} saved. Refresh the link to check whether the source still matches."
                )
            } else {
                format!(
                    "{saved} downloaded, but this source cannot resume. Refresh the link to start from a working address."
                )
            }
        } else {
            "Refresh the link to continue from a fresh download address.".into()
        };
        append_queue_retry(&mut guidance, j);
        let mut actions = Vec::new();
        if refresh_ok {
            actions.push(Action {
                title: "Refresh URL…",
                id: "inspector.refreshUrl",
                style: 1,
            });
        }
        if retry_scheduled {
            if retryable_action {
                actions.push(Action {
                    title: "Retry now",
                    id: "inspector.retry",
                    style: if refresh_ok { 0 } else { 1 },
                });
            }
            if j["canPause"] == true {
                actions.push(Action {
                    title: "Stop retry",
                    id: "inspector.stop",
                    style: 0,
                });
            }
        }
        return Some(Card {
            tone: if retry_scheduled {
                Tone::Warning
            } else {
                Tone::Error
            },
            heading,
            detail,
            guidance,
            actions,
        });
    }

    if local_net_blocked {
        let heading = "Local network address blocked".to_owned();
        let detail = clean_detail(raw_msg, &heading, code);
        let mut guidance =
            "Enable local network destinations in Options if you trust this address, or refresh the link."
                .to_owned();
        append_queue_retry(&mut guidance, j);
        let mut actions = Vec::new();
        if refresh_ok {
            actions.push(Action {
                title: "Refresh URL…",
                id: "inspector.refreshUrl",
                style: 1,
            });
        }
        if retry_scheduled && j["canPause"] == true {
            actions.push(Action {
                title: "Stop retry",
                id: "inspector.stop",
                style: 0,
            });
        }
        return Some(Card {
            tone: if retry_scheduled {
                Tone::Warning
            } else {
                Tone::Error
            },
            heading,
            detail,
            guidance,
            actions,
        });
    }

    if kind == "verificationFailed" {
        let heading = "File verification failed".to_owned();
        let detail = clean_detail(raw_msg, &heading, code);
        let mut guidance =
            "Check the verification details and expected hash before downloading again.".to_owned();
        append_queue_retry(&mut guidance, j);
        let mut actions = Vec::new();
        if retryable_action {
            actions.push(Action {
                title: "Retry",
                id: "inspector.retry",
                style: 1,
            });
        }
        if refresh_ok {
            actions.push(Action {
                title: "Refresh URL…",
                id: "inspector.refreshUrl",
                style: 0,
            });
        }
        return Some(Card {
            tone: Tone::Error,
            heading,
            detail,
            guidance,
            actions,
        });
    }

    if matches!(kind, "remoteChanged" | "rangeUnsupported") {
        let (heading, mut guidance) = if kind == "remoteChanged" {
            (
                "Remote file changed".to_owned(),
                "The file on the server changed while downloading. Refresh the link or retry to download the current file.".to_owned(),
            )
        } else {
            let msg = if let Some(saved) = saved.as_deref() {
                format!(
                    "{saved} downloaded, but the server does not support resuming. Retry to start from the beginning, or refresh the link."
                )
            } else {
                "The server does not support range requests. Retry to download from the beginning."
                    .into()
            };
            ("Server does not support resume".to_owned(), msg)
        };
        let detail = clean_detail(raw_msg, &heading, code);
        append_queue_retry(&mut guidance, j);
        let mut actions = Vec::new();
        if retryable_action {
            actions.push(Action {
                title: if retry_scheduled {
                    "Retry now"
                } else {
                    "Retry"
                },
                id: "inspector.retry",
                style: 1,
            });
        }
        if refresh_ok {
            actions.push(Action {
                title: "Refresh URL…",
                id: "inspector.refreshUrl",
                style: 0,
            });
        }
        if retry_scheduled && j["canPause"] == true {
            actions.push(Action {
                title: "Stop retry",
                id: "inspector.stop",
                style: 0,
            });
        }
        return Some(Card {
            tone: if retry_scheduled {
                Tone::Warning
            } else {
                Tone::Error
            },
            heading,
            detail,
            guidance,
            actions,
        });
    }

    let temporary = j["failure"]["isRetryable"] == true
        || matches!(kind, "network" | "timeout" | "dns" | "tls")
        || matches!(code, Some(408 | 429 | 500..=599));

    let (heading, mut guidance) = if temporary {
        let heading = match (kind, code) {
            ("timeout", _) | (_, Some(408)) => with_http_code("Connection timed out", code),
            ("dns", _) => "Could not resolve host".into(),
            ("tls", _) => "Secure connection failed".into(),
            ("network", _) => "Connection interrupted".into(),
            (_, Some(429)) => "Server rate limited (HTTP 429)".into(),
            (_, Some(c)) if (500..600).contains(&c) => format!("Server error (HTTP {c})"),
            _ => with_http_code("Temporary download failure", code),
        };
        let guidance = if let Some(saved) = saved.as_deref() {
            if can_resume_saved {
                format!(
                    "This looks like a temporary error. {saved} saved — retry to resume from where it stopped."
                )
            } else {
                "This looks like a temporary error. Retry to download again from the beginning."
                    .into()
            }
        } else {
            "This looks like a temporary error. Retry when the connection or server is ready."
                .into()
        };
        (heading, guidance)
    } else {
        let heading = with_http_code("Download failed", code);
        let guidance = if refresh_ok {
            if let Some(saved) = saved.as_deref().filter(|_| can_resume_saved) {
                format!(
                    "{saved} saved. Retry the download, or refresh the URL if the address changed."
                )
            } else {
                "Retry the download, or refresh the URL if the address changed.".into()
            }
        } else {
            "Check the error details, then retry.".into()
        };
        (heading, guidance)
    };

    let detail = clean_detail(raw_msg, &heading, code);
    append_queue_retry(&mut guidance, j);
    let mut actions = Vec::new();
    if retryable_action {
        actions.push(Action {
            title: if retry_scheduled {
                "Retry now"
            } else {
                "Retry"
            },
            id: "inspector.retry",
            style: 1,
        });
    }
    if refresh_ok && !temporary {
        actions.push(Action {
            title: "Refresh URL…",
            id: "inspector.refreshUrl",
            style: 0,
        });
    }
    if retry_scheduled && j["canPause"] == true {
        actions.push(Action {
            title: "Stop retry",
            id: "inspector.stop",
            style: 0,
        });
    }
    Some(Card {
        tone: if retry_scheduled {
            Tone::Warning
        } else {
            Tone::Error
        },
        heading,
        detail,
        guidance,
        actions,
    })
}

pub(super) fn draw_card(d: &mut Dock<'_, '_>, r: Rect, card: &Card) -> f32 {
    let inner_x = r.x + 11.;
    let inner_w = (r.w - 22.).max(1.);
    let heading_h = d.p.paragraph_height(Semibold, 12.5, inner_w, &card.heading);
    let detail_h = card
        .detail
        .as_deref()
        .map_or(0., |text| d.p.paragraph_height(Ui, 12., inner_w, text));
    let guidance_h = if card.guidance.is_empty() {
        0.
    } else {
        d.p.paragraph_height(Ui, 12., inner_w, &card.guidance)
    };
    let buttons: Vec<(&str, &str, u8)> = card
        .actions
        .iter()
        .map(|action| (action.title, action.id, action.style))
        .collect();
    let actions_h = d.actions_height(inner_w, &buttons);

    let mut content_h = heading_h;
    if detail_h > 0. {
        content_h += 4. + detail_h;
    }
    if guidance_h > 0. {
        content_h += 4. + guidance_h;
    }
    if actions_h > 0. {
        content_h += 8. + actions_h;
    }
    let total_h = (content_h + 20.).max(46.);

    let (bg, tone_color) = match card.tone {
        Tone::Error => (
            if d.dark {
                [52, 32, 30]
            } else {
                [253, 241, 240]
            },
            d.error,
        ),
        Tone::Warning => (
            if d.dark {
                [49, 42, 29]
            } else {
                [254, 248, 235]
            },
            d.tone("retryWaiting"),
        ),
    };
    let border = mix(bg, tone_color, 0.35);
    d.p.frame(Rect::new(r.x, r.y, r.w, total_h), 6., bg, border);

    let mut y = r.y + 10.;
    y += d.p.paragraph(
        Semibold,
        12.5,
        inner_x,
        y,
        inner_w,
        &card.heading,
        tone_color,
    );
    if let Some(detail) = card.detail.as_deref() {
        y += 4.;
        y += d.p.paragraph(Ui, 12., inner_x, y, inner_w, detail, d.ink);
    }
    if !card.guidance.is_empty() {
        y += 4.;
        y +=
            d.p.paragraph(Ui, 12., inner_x, y, inner_w, &card.guidance, d.muted);
    }
    if !buttons.is_empty() {
        y += 8.;
        d.actions(Rect::new(inner_x, y, inner_w, 26.), &buttons);
    }
    r.y + total_h + 11.
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn expired_http_link_shows_saved_bytes_and_refresh_action() {
        let job = json!({
            "state": "failed",
            "url": "https://cdn.example/signed/file.zip?token=secret",
            "receivedBytes": 3_686_400_000_u64,
            "totalBytes": 5_120_000_000_u64,
            "resumeSupported": true,
            "canResume": true,
            "failure": {
                "kind": "expiredUrl",
                "httpStatus": 403,
                "message": "Signed link https://cdn.example/file.zip?token=secret expired",
                "isRetryable": false,
                "isResumable": true
            }
        });
        let card = plan(&job, "failed", false).expect("expired job needs a recovery card");
        assert_eq!(card.tone, Tone::Error);
        assert_eq!(card.heading, "Download link expired (HTTP 403)");
        assert_eq!(
            card.detail.as_deref(),
            Some("Signed link [link] expired"),
            "signed URLs must be redacted from failure messages"
        );
        assert!(card.guidance.contains("3.43 GB saved."));
        assert!(card.guidance.contains("Refresh the link"));
        assert_eq!(card.action_ids(), vec!["inspector.refreshUrl"]);
        assert!(card.has_primary());
    }

    #[test]
    fn provider_expired_failure_never_offers_refresh_url() {
        let job = json!({
            "state": "failed",
            "isRemote": true,
            "remoteProvider": "TorBox",
            "url": "remote://torbox/file/1/2",
            "receivedBytes": 524_288_000_u64,
            "canResume": true,
            "failure": {
                "kind": "expiredUrl",
                "httpStatus": 410,
                "message": "Link expired on CDN",
                "isRetryable": false,
                "isResumable": true
            }
        });
        let card = plan(&job, "failed", false).unwrap();
        assert_eq!(card.heading, "TorBox download link expired");
        assert!(card.guidance.contains("500 MB saved."));
        assert!(card.guidance.contains("fresh link from TorBox"));
        assert_eq!(card.action_ids(), vec!["inspector.retry"]);
        assert!(!card.action_ids().contains(&"inspector.refreshUrl"));
    }

    #[test]
    fn temporary_failure_and_scheduled_queue_retry_offer_retry_now_and_stop() {
        let job = json!({
            "state": "failed",
            "url": "https://mirror.example/archive.tar.gz",
            "receivedBytes": 10_485_760_u64,
            "canResume": true,
            "canPause": true,
            "queueRetryCount": 2,
            "queueRetryAt": "2026-12-15T14:32:10+03:00",
            "failure": {
                "kind": "timeout",
                "message": "The connection stalled while reading.",
                "isRetryable": true,
                "isResumable": true
            }
        });
        let card = plan(&job, "failed", false).unwrap();
        assert_eq!(card.tone, Tone::Warning);
        assert_eq!(card.heading, "Connection timed out");
        assert!(card.guidance.contains("10 MB saved"));
        assert!(card.guidance.contains("14:32:10 UTC+03:00 (retry #2)"));
        assert_eq!(card.action_ids(), vec!["inspector.retry", "inspector.stop"]);
        assert_eq!(card.actions[0].title, "Retry now");
        assert_eq!(card.actions[1].title, "Stop retry");
    }

    #[test]
    fn retry_waiting_surfaces_host_slot_and_stop_action() {
        let job = json!({
            "state": "retryWaiting",
            "waitingForHost": "files.example",
            "statusNote": "Waiting for a connection slot",
            "canPause": true
        });
        let card = plan(&job, "retryWaiting", false).unwrap();
        assert_eq!(card.tone, Tone::Warning);
        assert_eq!(card.heading, "Waiting for files.example");
        assert_eq!(
            card.detail.as_deref(),
            Some("Waiting for a connection slot")
        );
        assert_eq!(card.action_ids(), vec!["inspector.stop"]);
    }

    #[test]
    fn permanent_content_failure_disables_retry_and_omits_card_actions() {
        let job = json!({
            "state": "failed",
            "isTerminal": true,
            "canResume": false,
            "failure": {
                "kind": "unsupported",
                "message": "Streaming playlists aren't downloaded; use a video downloader.",
                "isRetryable": false,
                "isResumable": false
            }
        });
        assert!(!can_retry(&job));
        let card = plan(&job, "failed", false).unwrap();
        assert_eq!(card.heading, "Download not supported");
        assert!(card.actions.is_empty());
    }

    #[test]
    fn disk_full_pause_and_storage_failure_respect_folder_disabled() {
        let paused = json!({
            "state": "paused",
            "canResume": true,
            "torrent": {"fileCount": 2},
            "failure": {"kind": "diskFull", "message": "There is not enough space on the disk."}
        });
        let card = plan(&paused, "paused", false).unwrap();
        assert_eq!(card.tone, Tone::Warning);
        assert_eq!(
            card.action_ids(),
            vec!["inspector.resume", "inspector.folder"]
        );
        let remote = plan(&paused, "paused", true).unwrap();
        assert_eq!(remote.action_ids(), vec!["inspector.resume"]);

        let failed_perm = json!({
            "state": "failed",
            "canResume": true,
            "failure": {"kind": "permission", "message": "Access is denied."}
        });
        let perm_card = plan(&failed_perm, "failed", true).unwrap();
        assert_eq!(perm_card.heading, "Folder permission denied");
        assert_eq!(perm_card.action_ids(), vec!["inspector.retry"]);
    }

    #[test]
    fn verification_failure_does_not_claim_saved_bytes_and_torrent_failure_never_refreshes_url() {
        let bad_hash = json!({
            "state": "failed",
            "receivedBytes": 1024,
            "canResume": true,
            "failure": {
                "kind": "verificationFailed",
                "message": "SHA-256 mismatch.",
                "isRetryable": false,
                "isResumable": false
            }
        });
        let card = plan(&bad_hash, "failed", false).unwrap();
        assert!(!card.guidance.contains("saved"));
        assert!(!card.guidance.contains("deleted"));
        assert!(card.guidance.contains("expected hash"));
        assert_eq!(
            card.action_ids(),
            vec!["inspector.retry", "inspector.refreshUrl"]
        );

        let tor = json!({
            "state": "failed",
            "canResume": true,
            "torrent": {"fileCount": 3},
            "failure": {"kind": "unknown", "message": "Metadata unusable", "isRetryable": false}
        });
        let tor_card = plan(&tor, "failed", false).unwrap();
        assert_eq!(tor_card.heading, "Torrent failed");
        assert_eq!(tor_card.action_ids(), vec!["inspector.retry"]);
        assert!(!tor_card.action_ids().contains(&"inspector.refreshUrl"));
    }

    #[test]
    fn queued_and_normal_states_do_not_produce_recovery_cards() {
        assert!(plan(&json!({"state": "queued"}), "queued", false).is_none());
        assert!(plan(&json!({"state": "downloading"}), "downloading", false).is_none());
        assert!(plan(&json!({"state": "paused"}), "paused", false).is_none());
        assert!(plan(&json!({"state": "completed"}), "completed", false).is_none());
    }
}

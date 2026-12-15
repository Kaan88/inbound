use super::*;
use sha2::{Digest, Sha256};

pub(super) struct Review {
    pub binding: Value,
    pub keys: Vec<Key>,
    pub drawn: Option<usize>,
    pub visible: Vec<usize>,
    pub layout: Option<(f32, f32)>,
}

pub(super) fn address(host: &str, port: i64) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

pub(super) struct Key {
    pub algorithm: String,
    pub fingerprint: String,
    pub entry: String,
    pub selected: bool,
}

// SSH uses standard base64: padded for the public blob, unpadded for SHA-256.
fn decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut bits, mut count) = (0u16, 0);
    for c in s.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u16::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    (bits == 0 && count < 6).then_some(out)
}

fn key(v: &Value) -> Option<Key> {
    let entry = text(v, "entry");
    let (algorithm, encoded) = entry.split_once(' ')?;
    if algorithm != text(v, "type")
        || !matches!(
            algorithm,
            "ssh-ed25519"
                | "ecdsa-sha2-nistp256"
                | "ecdsa-sha2-nistp384"
                | "ecdsa-sha2-nistp521"
                | "ssh-rsa"
        )
        || encoded.len() > 350_000
        || !encoded.len().is_multiple_of(4)
    {
        return None;
    }
    let raw = encoded.trim_end_matches('=');
    if encoded.len() - raw.len() > 2 {
        return None;
    }
    let blob = decode(raw)?;
    let key_type_len = u32::from_be_bytes(blob.get(..4)?.try_into().ok()?) as usize;
    if key_type_len != algorithm.len()
        || blob.get(4..4 + key_type_len)? != algorithm.as_bytes()
        || blob.len() <= 8 + key_type_len
    {
        return None;
    }
    let fingerprint = text(v, "fingerprint");
    let digest = fingerprint.strip_prefix("SHA256:")?;
    if digest.len() != 43 || decode(digest)?[..] != Sha256::digest(&blob)[..] {
        return None;
    }
    Some(Key {
        algorithm: algorithm.into(),
        fingerprint: fingerprint.into(),
        entry: entry.into(),
        selected: false,
    })
}

pub(super) fn offered(values: &[Value]) -> Vec<Key> {
    let mut keys = Vec::<Key>::new();
    for k in values.iter().filter_map(key) {
        if !keys.iter().any(|other| other.entry == k.entry) {
            keys.push(k);
        }
    }
    if let Some(first) = keys.first_mut() {
        first.selected = true;
    }
    keys
}

impl Review {
    pub fn allowed(&self) -> bool {
        self.keys.is_empty() || self.keys.iter().any(|key| key.selected)
    }
}

impl Sites {
    pub(super) fn ssh_failure(&mut self, body: &Value) {
        self.changed_key = body["problem"] == "hostKeyChanged"
            || !rows(&self.site, "hostKeys").is_empty()
            || !rows(body, "acceptedFingerprints").is_empty();
        let host = text(&self.site, "host");
        let port = num(&self.site, "port");
        if self.id().is_empty()
            || host.is_empty()
            || host.contains(char::is_whitespace)
            || !(1..=65535).contains(&port)
        {
            self.notice = "Invalid SSH endpoint. Nothing was trusted.".into();
            return;
        }
        let mut probe = json!({"host":host,"port":port,"binding":identity(&self.site)});
        if !self.changed_key {
            self.push("sites.probe", probe);
            return;
        }
        let shown = text(body, "offeredFingerprint");
        let valid = shown
            .strip_prefix("SHA256:")
            .is_some_and(|digest| digest.len() == 43 && decode(digest).is_some());
        let mut lines = vec![
            address(host, port),
            "Someone may be intercepting this connection. Verify the change with the server administrator before replacing any keys.".into(),
            format!("Shown now: {}", if valid { shown } else { "unknown" }),
        ];
        for old in rows(body, "acceptedFingerprints")
            .iter()
            .filter_map(Value::as_str)
            .chain(
                rows(&self.site, "hostKeys")
                    .iter()
                    .map(|k| text(k, "fingerprint")),
            )
            .filter(|fp| !fp.is_empty())
        {
            let line = format!("Trusted: {old}");
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        self.notice.clear();
        if valid {
            probe["offeredFingerprint"] = json!(shown);
            self.ask(
                "SSH host key changed!",
                lines,
                "Check again",
                "sites.probe",
                probe,
            );
        } else {
            lines.push("No verifiable fingerprint was supplied. Nothing was changed. Test the remote again.".into());
            self.ask("SSH host key changed!", lines, "", "", Value::Null);
        }
    }

    pub(super) fn review_probe(&mut self, req: &Value, keys: &[Value]) {
        if req["binding"] != identity(&self.site) {
            self.notice = "Remote changed. Test it again.".into();
            return;
        }
        let shown = text(req, "offeredFingerprint");
        self.changed_key = !shown.is_empty();
        if !self.changed_key {
            self.review_keys(keys, false);
            return;
        }
        // Match a validated public blob, not just the fingerprint field in the reply.
        let mut verified = offered(keys);
        if verified.len() > 16 || !verified.iter().any(|k| k.fingerprint == shown) {
            self.notice = "The server did not show the same key again. Nothing was changed. Test the remote again.".into();
            return;
        }
        for key in &mut verified {
            key.selected = key.fingerprint == shown;
        }
        let host = text(req, "host");
        let port = num(req, "port");
        self.ask(
            "Replace the trusted key?",
            vec![
                address(host, port),
                format!("Shown again: {shown}"),
                "This will forget the previous keys and trust only the selected keys.".into(),
            ],
            "Replace key",
            "sites.trustSftpEndpoint",
            json!({"id":self.id(),"expectedHost":host,"expectedPort":port}),
        );
        self.bind_review(verified);
    }

    pub(super) fn can_forget_certificate(&self) -> bool {
        self.review_supported(&self.site)
            && matches!(text(&self.site, "kind"), "ftp" | "webdav" | "s3")
            && self.site["encrypted"] == true
            && !rows(&self.site, "trustedCertificates").is_empty()
    }

    pub(super) fn ask_forget_certificate(&mut self) {
        let mut lines = vec![
            address(text(&self.site, "host"), num(&self.site, "port")),
            "Stop trusting this remote’s saved certificates? Use Test to review the certificate again before connecting.".into(),
        ];
        for cert in rows(&self.site, "trustedCertificates") {
            lines.push(text(cert, "fingerprint").into());
        }
        self.ask(
            "Forget the certificate?",
            lines,
            "Forget",
            "sites.trust",
            json!({"id":self.id(),"forgetCertificates":true,"binding":identity(&self.site),
                "expectedRevision":self.site["revision"]}),
        );
    }

    pub(super) fn forgot_certificate(&mut self, kind: &str, req: &Value, body: &Value) {
        let updated = &body["site"];
        if kind != "sites.result"
            || body["ok"] != true
            || updated["id"] != req["id"]
            || !rows(updated, "trustedCertificates").is_empty()
        {
            self.notice = "Could not verify the certificate change. Refresh the remote.".into();
            return;
        }
        // Only a fresh list may replace the cached row. Do not reconnect.
        self.site = Value::Null;
        self.remote = Pane::default();
        self.push("sites.list", json!({}));
        self.notice = "Certificate forgotten. Use Test to review it again.".into();
    }

    pub(super) fn bind_review(&mut self, keys: Vec<Key>) {
        let saved = self
            .confirm
            .as_ref()
            .is_some_and(|c| matches!(c.cmd.0.as_str(), "sites.trust" | "sites.trustSftpEndpoint"));
        if saved && !self.review_supported(&self.site) {
            self.reset_dialog();
            self.notice = "Refresh the remote or update the Host before trusting it.".into();
            return;
        }
        self.notice.clear();
        if let Some(c) = &mut self.confirm {
            if saved {
                c.cmd.1["expectedRevision"] = self.site["revision"].clone();
            }
            c.trust = Some(Review {
                binding: identity(&self.site),
                keys,
                drawn: None,
                visible: vec![],
                layout: None,
            });
        }
    }

    pub(super) fn review_action(&mut self, id: &str) -> bool {
        let Some(c) = &mut self.confirm else {
            return false;
        };
        if c.cmd.0 == "sites.probe" || c.cmd.1["forgetCertificates"] == true {
            if c.cmd.1["binding"] != identity(&self.site) {
                self.reset_dialog();
                self.notice = "Remote changed. Review it again.".into();
                return true;
            }
            if id == "confirm" && self.page == self.last_page && c.cmd.0 == "sites.trust" {
                c.cmd.1.as_object_mut().unwrap().remove("binding");
            }
            return false;
        }
        let Some(review) = &mut c.trust else {
            return false;
        };
        if review.binding != identity(&self.site) {
            self.reset_dialog();
            self.notice = "Remote changed. Reopen it before trusting the server.".into();
            return true;
        }
        if review.drawn != Some(self.page) {
            return true;
        }
        if let Some(index) = id
            .strip_prefix("trustKey:")
            .and_then(|i| i.parse::<usize>().ok())
        {
            if review.visible.contains(&index)
                && let Some(key) = review.keys.get_mut(index)
            {
                key.selected = !key.selected;
                review.drawn = None;
            }
            return true;
        }
        if id == "confirm" {
            if self.page != self.last_page || !review.allowed() {
                return true;
            }
            if !review.keys.is_empty() {
                c.cmd.1["entries"] = json!(
                    review
                        .keys
                        .iter()
                        .filter(|k| k.selected)
                        .map(|k| &k.entry)
                        .collect::<Vec<_>>()
                );
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FP: &str = "SHA256:C6bBiC9Vzr9QZtNlbgJ0d3eOboon8RfIQC6dAnnmnLw";
    const ENTRY: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAINDxRID8XFIjkgIjtqAl/qyZJTP/p3x/pT9RrPUFebO6";

    fn remote() -> Sites {
        Sites {
            visible: true,
            hello: json!({"capabilities":["sites","sitesReviewGuard"]}),
            site: json!({"kind":"sftp","id":"a","host":"nas","port":22,"revision":"11111111111111111111111111111111"}),
            ..Default::default()
        }
    }

    fn warning() -> Sites {
        let mut s = remote();
        s.pending = Some(("sites.test".into(), json!({"id":"a"})));
        s.reply(
            "sites.result",
            &json!({"ok":false,"problem":"hostKeyChanged",
            "offeredFingerprint":FP,"acceptedFingerprints":["old"]}),
        );
        let lines = &s.confirm.as_ref().unwrap().lines;
        assert!(lines.contains(&format!("Shown now: {FP}")));
        assert!(lines.contains(&"Trusted: old".to_owned()));
        assert!(s.next_command().is_none());
        assert!(s.action("sites.confirm").is_none());
        s.last_page = 0;
        s
    }

    #[test]
    fn replacement_requires_two_confirmations_and_the_original_key() {
        for matches in [false, true] {
            let mut s = warning();
            assert_eq!(
                s.action("sites.confirm").unwrap(),
                ("sites.probe".to_owned(), json!({"host":"nas","port":22}))
            );
            let key = if matches {
                json!({"type":"ssh-ed25519","entry":ENTRY,"fingerprint":FP})
            } else {
                json!({"type":"ecdsa-sha2-nistp256","entry":"ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBA8NeJxAOl6ZbeatMc7256PINAb0I+ZeOfU/DElum3jET+CNsuHq2YY3iW612TWcLCzti12Mdkl2JMe6eN8Y1L8=",
                    "fingerprint":"SHA256:ri+Wm6QhE0X8yCuQpNiznpeiP4/X8fL6bBee67kIlyk"})
            };
            s.reply("sites.probeResult", &json!({"ok":true,"keys":[key]}));
            assert!(s.next_command().is_none());
            assert!(s.action("sites.confirm").is_none());
            if matches {
                s.last_page = 0;
                s.confirm.as_mut().unwrap().trust.as_mut().unwrap().drawn = Some(0);
                assert_eq!(
                    s.action("sites.confirm").unwrap(),
                    (
                        "sites.trustSftpEndpoint".into(),
                        json!({"id":"a","expectedHost":"nas","expectedPort":22,"entries":[ENTRY],
                            "expectedRevision":"11111111111111111111111111111111"})
                    )
                );
            } else {
                assert!(s.confirm.is_none());
            }
        }
    }

    #[test]
    fn missing_fingerprint_cancel_and_endpoint_change_do_not_probe() {
        let mut s = remote();
        s.ssh_failure(&json!({"problem":"hostKeyChanged"}));
        s.last_page = 0;
        assert!(s.action("sites.confirm").is_none());
        let mut s = warning();
        s.action("sites.cancel");
        assert!(s.next_command().is_none());
        let mut s = warning();
        s.site["port"] = json!(2222);
        assert!(s.action("sites.confirm").is_none());
        assert!(s.confirm.is_none());
    }

    #[test]
    fn forgetting_tls_requires_confirmation_and_does_not_reconnect() {
        let mut s = remote();
        s.action("sites.forgetCertificate");
        assert!(s.confirm.is_none());
        s.site = json!({"kind":"webdav","id":"a","host":"nas","port":443,"revision":"11111111111111111111111111111111",
            "encrypted":true,"trustedCertificates":[{"fingerprint":"old"}]});
        assert!(s.action("sites.forgetCertificate").is_none());
        s.action("sites.cancel");
        assert!(s.next_command().is_none());
        s.action("sites.forgetCertificate");
        s.last_page = 0;
        assert_eq!(
            s.action("sites.confirm").unwrap(),
            (
                "sites.trust".into(),
                json!({"id":"a","forgetCertificates":true,"expectedRevision":"11111111111111111111111111111111"})
            )
        );
        let mut updated = s.site.clone();
        updated["trustedCertificates"] = json!([]);
        s.reply("sites.result", &json!({"ok":true,"site":updated}));
        assert_eq!(s.next_command().unwrap().0, "sites.list");
        s.reply("sites.listResult", &json!({"sites":[updated]}));
        assert_eq!(s.sites, vec![updated]);
        assert!(!s.can_forget_certificate());
        assert!(s.next_command().is_none());
    }
}

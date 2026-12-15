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
    pub(super) fn bind_review(&mut self, keys: Vec<Key>) {
        self.notice.clear();
        if let Some(c) = &mut self.confirm {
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

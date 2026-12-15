use super::{Add, LIMIT, clipboard_url, embedded_credentials, inputs};

impl Add {
    /// One-shot prefill on explicit Add, independent of background monitoring.
    pub(crate) fn seed_clipboard(&mut self, read: impl FnOnce() -> Option<String>) {
        if self.managed.is_some() || !self.links.is_empty() || self.busy() {
            return;
        }
        if let Some(seed) = read().as_deref().and_then(links) {
            self.set_links(&seed);
            // Unlike an explicit paste, opening Add isn't consent to check a URL.
            self.due = None;
        }
    }
}

fn links(text: &str) -> Option<String> {
    const MAX_BYTES: usize = 4 * 1024 * 1024;
    if text.len() > MAX_BYTES {
        return None;
    }
    let mut accepted = Vec::new();
    let mut remaining = LIMIT;
    let mut bytes = MAX_BYTES;
    for input in text.split(['\r', '\n']).flat_map(inputs::extract) {
        // extract also returns unsupported lines for manual review. Never put
        // those, surrounding prose or local paths into the editor automatically.
        if !clipboard_url(input) && !magnet(input) {
            continue;
        }
        let expanded = match inputs::expand_input(input, remaining) {
            Ok(urls) => urls,
            Err(super::numbered::BAD) => continue,
            Err(_) => return None,
        };
        remaining -= expanded.len();
        for url in &expanded {
            bytes = bytes.checked_sub(url.len())?;
        }
        // A numbered/list expression can introduce a sensitive query key.
        if expanded.iter().all(|url| !embedded_credentials(url)) {
            accepted.push(input);
        }
    }
    (!accepted.is_empty()).then(|| accepted.join("\n"))
}

fn magnet(input: &str) -> bool {
    input.len() <= 8192
        && input
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("magnet:?"))
        && !input.chars().any(|c| c.is_control() || c.is_whitespace())
        && input[8..].split('&').any(|part| {
            part.get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("xt=urn:"))
                && part.len() > 7
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_read_requires_an_empty_local_sheet() {
        let mut add = Add::default();
        add.seed_clipboard(|| None);
        assert!(add.input_text().is_empty());
        add.set_links("https://example.org/explicit");
        add.seed_clipboard(|| panic!("explicit input"));
        add.set_links("");
        add.set_managed("");
        add.seed_clipboard(|| panic!("managed"));
    }

    #[test]
    fn clipboard_seed_reviews_only_links_and_keeps_batch_and_magnet_routes() {
        let mut add = Add::default();
        let magnet = "magnet:?xt=urn:btih:abc&dn=sample";
        add.seed_clipboard(|| {
            Some(format!(
                "private note\r\nSee https://example.org/[01-02].zip and {magnet}.\n\
                 C:\\private.torrent\nhttps://user:pass@example.org/file\n\
                 https://example.org/?[token,key]=secret\n{magnet}&token=secret"
            ))
        });
        assert_eq!(
            add.input_text(),
            format!("https://example.org/[01-02].zip\n{magnet}")
        );
        assert_eq!(add.rows.len(), 3);
        assert_eq!(add.handoff("add.torrent.2"), Some(("torrent-add", magnet)));
        assert!(add.action("add.next").is_none());
    }

    #[test]
    fn malformed_clipboard_ranges_do_not_hide_valid_links_or_magnet_handoffs() {
        let mut add = Add::default();
        let magnet = "magnet:?xt=urn:btih:abc&dn=sample";
        add.seed_clipboard(||Some(format!(
            "https://files.test/[1-]\nhttps://files.test/[part-1,part-2]\nhttps://files.test/[a-b,,c]\n{magnet}"
        )));
        assert_eq!(add.rows.len(), 3);
        assert_eq!(add.rows[0].url, "https://files.test/part-1");
        assert_eq!(add.rows[1].url, "https://files.test/part-2");
        assert_eq!(add.handoff("add.torrent.2"), Some(("torrent-add", magnet)));
        assert!(add.due.is_none());
    }

    #[test]
    fn single_clipboard_link_never_starts_a_check_or_submission() {
        for configured in [false, true] {
            let mut add = Add::default();
            add.set_provider_configured(configured);
            add.seed_clipboard(|| Some("https://example.org/file".into()));
            assert_eq!(add.focus_id(), "add.cancel");
            assert!(add.due.is_none());
            assert!(add.action("add.next").is_none());
            assert!(add.take_action().is_none());
        }
    }

    #[test]
    fn unsupported_or_oversized_clipboard_does_not_seed_partial_input() {
        assert!(links("private note\nftp://example.org/file\nmagnet:?dn=private").is_none());
        assert!(links("https://example.org/file\nhttps://example.org/[1-1000]").is_none());
    }
}

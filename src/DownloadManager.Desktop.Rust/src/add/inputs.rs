use super::{address, embedded_credentials, expand};

fn starts(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len())
        .is_some_and(|v| v.eq_ignore_ascii_case(prefix))
}

// Consume a complete URL before looking for another scheme: signed redirects
// and magnet tracker parameters can themselves contain literal URLs.
pub(super) fn extract(line: &str) -> impl Iterator<Item = &str> {
    let mut rest = line.trim();
    let mut found = false;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let Some((start, _)) = rest.char_indices().find(|&(i, _)| {
            ["https://", "http://", "magnet:?", "ftp://", "ftps://"]
                .iter()
                .any(|prefix| starts(&rest[i..], prefix))
        }) else {
            // Keep unsupported lines and local paths (including spaces) reviewable.
            return (!found).then(|| std::mem::take(&mut rest));
        };
        let input = &rest[start..];
        // A standalone URL can contain apostrophes and unpaired parentheses,
        // especially in a signed query. Keep it byte-for-byte.
        if !found
            && start == 0
            && !input.contains(['"', '<', '>', '`'])
            && !input.chars().any(char::is_whitespace)
        {
            return Some(std::mem::take(&mut rest));
        }
        let mut brackets = 0usize;
        let mut parentheses = 0usize;
        let end = input
            .find(|c: char| match c {
                '[' => {
                    brackets += 1;
                    false
                }
                ']' if brackets > 0 => {
                    brackets -= 1;
                    false
                }
                '(' => {
                    parentheses += 1;
                    false
                }
                ')' if parentheses > 0 => {
                    parentheses -= 1;
                    false
                }
                '"' | '\'' | '<' | '>' | '`' | ']' | ')' | '}' => true,
                _ => c.is_whitespace() && brackets == 0,
            })
            .unwrap_or(input.len());
        rest = &input[end..];
        let token = &input[..end];
        // Do not strip meaningful punctuation from a standalone signed URL.
        let token = if found || start != 0 || !rest.is_empty() {
            token.trim_end_matches(['.', ',', ';', '!', '?'])
        } else {
            token
        };
        found = true;
        Some(token)
    })
}

pub(super) fn sensitive(line: &str) -> bool {
    embedded_credentials(line) || extract(line).any(embedded_credentials)
}

pub(super) fn expand_input(input: &str, limit: usize) -> Result<Vec<String>, &'static str> {
    // Brackets in magnet display names and local filenames are literal.
    if limit > 0 && input.len() <= 8192 && (starts(input, "magnet:?") || !input.contains("://")) {
        return Ok(vec![input.to_owned()]);
    }
    expand(input, limit)
}

pub(super) fn no_path(url: &str) -> bool {
    let Some((_, tail)) = url.split_once("://") else {
        return false;
    };
    let path = tail.split('#').next().unwrap_or_default();
    !path.contains('?') && path.split_once('/').is_none_or(|(_, file)| file.is_empty())
}

// Basic authentication is local and HTTPS-only. Reject ambiguous authorities
// rather than guessing how the Host would normalize userinfo, escapes or ports.
pub(super) fn origin(url: &str) -> Option<(String, u16)> {
    if !starts(url, "https://") {
        return None;
    }
    let (authority, _) = address(url).ok()?;
    let (host, port) = if let Some(tail) = authority.strip_prefix('[') {
        let (ip, suffix) = tail.split_once(']')?;
        let ip = ip.parse::<std::net::Ipv6Addr>().ok()?;
        (ip.to_string(), suffix)
    } else {
        let (host, suffix) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
        if host.len() > 253
            || host.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
        {
            return None;
        }
        (host.to_ascii_lowercase(), suffix)
    };
    let port = if port.is_empty() {
        443
    } else {
        let digits = port.strip_prefix(':')?;
        if !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        digits.parse::<u16>().ok().filter(|&n| n != 0)?
    };
    Some((host, port))
}

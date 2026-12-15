pub(super) const BAD: &str = "Invalid range or list";
const BIG: &str = "Too many links or too much text";

/// Expand groups after the authority in input order. Keep literal filename tags and date
/// stamps intact, even when a later group in the same URL is a range.
pub(crate) fn expand(line: &str, limit: usize) -> Result<Vec<String>, &'static str> {
    if line.len() > 8192 || limit == 0 || line.matches('[').count() > 32 {
        return Err(BIG);
    }
    let mut rest = line;
    if let Some((_, tail)) = line.split_once("://") {
        let end = tail.find(['/', '?', '#']).unwrap_or(tail.len());
        let authority = &tail[..end];
        if authority.contains(['[', ']']) {
            let (ip, port) = authority
                .strip_prefix('[')
                .and_then(|s| s.split_once(']'))
                .ok_or(BAD)?;
            if ip.parse::<std::net::Ipv6Addr>().is_err()
                || !(port.is_empty()
                    || port
                        .strip_prefix(':')
                        .is_some_and(|p| p.parse::<u16>().is_ok()))
            {
                return Err(BAD);
            }
        }
        rest = &tail[end..];
    }
    let mut values = vec![line[..line.len() - rest.len()].to_owned()];
    while let Some((prefix, tail)) = rest.split_once('[') {
        let (token, next) = tail.split_once(']').ok_or(BAD)?;
        if token.contains('[') || prefix.contains(']') {
            return Err(BAD);
        }
        let cap = limit / values.len();
        let mut parts = Vec::new();
        if token.contains(',') {
            for item in token.split(',').map(str::trim) {
                if item.is_empty() || item.contains(char::is_whitespace) {
                    return Err(BAD);
                }
                if parts.len() >= cap {
                    return Err(BIG);
                }
                parts.push(item.to_owned());
            }
        } else if let Some((a, b)) = token.split_once('-') {
            let (a, b) = (a.trim(), b.trim());
            if a.is_empty() || b.is_empty() {
                return Err(BAD);
            }
            if a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()) {
                let padded =
                    (a.len() > 1 && a.starts_with('0')) || (b.len() > 1 && b.starts_with('0'));
                if padded && a.len() != b.len() {
                    parts.push(format!("[{token}]"));
                } else {
                    let start = a.parse::<u32>().map_err(|_| BIG)?;
                    let end = b.parse::<u32>().map_err(|_| BIG)?;
                    if start.abs_diff(end) as usize >= cap || a.len().max(b.len()) > 6 {
                        return Err(BIG);
                    }
                    let width = if padded { a.len() } else { 0 };
                    for i in 0..=start.abs_diff(end) {
                        let n = if start <= end { start + i } else { start - i };
                        parts.push(format!("{n:0width$}"));
                    }
                }
            } else if let ([a], [b]) = (a.as_bytes(), b.as_bytes()) {
                if !a.is_ascii_alphabetic()
                    || !b.is_ascii_alphabetic()
                    || a.is_ascii_uppercase() != b.is_ascii_uppercase()
                {
                    return Err(BAD);
                }
                if a.abs_diff(*b) as usize >= cap {
                    return Err(BIG);
                }
                for i in 0..=a.abs_diff(*b) {
                    parts.push(char::from(if a <= b { *a + i } else { *a - i }).to_string());
                }
            } else {
                parts.push(format!("[{token}]"));
            }
        } else {
            parts.push(format!("[{token}]"));
        }
        let mut product = Vec::with_capacity(values.len() * parts.len());
        for head in values {
            for part in &parts {
                product.push(format!("{head}{prefix}{part}"));
            }
        }
        values = product;
        rest = next;
    }
    if rest.contains(']') {
        return Err(BAD);
    }
    for value in &mut values {
        value.push_str(rest);
    }
    Ok(values)
}

#[test]
fn named_tags_dates_and_ipv6_survive_cartesian_expansion() {
    let base = "https://[::1]:8443/[final-v2]/[2024-01]/";
    assert_eq!(
        expand(&format!("{base}[02-01][b-a].[zip,rar]"), 8).unwrap(),
        [
            "02b.zip", "02b.rar", "02a.zip", "02a.rar", "01b.zip", "01b.rar", "01a.zip", "01a.rar"
        ]
        .map(|name| format!("{base}{name}"))
    );
    for bad in [
        "https://mirror[1-2].test/file",
        "https://files.test/[01-03]]",
        "https://files.test/[a,,b]",
        "https://files.test/[01-03][a-c]",
    ] {
        assert!(expand(bad, 8).is_err(), "{bad}");
    }
}

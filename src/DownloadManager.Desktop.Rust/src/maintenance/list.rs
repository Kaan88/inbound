//! JobListFile's allowlist. Never serialize a JobDto (or pass file JSON to job.add).
use serde_json::{Value, json};
use std::collections::VecDeque;

pub(super) fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn property<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}
fn number(v: &Value) -> Option<i32> {
    v.as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .or_else(|| v.as_str()?.parse().ok())
}
fn strings(input: &Value, out: &mut Value, keys: &[&str]) -> Option<()> {
    for &key in keys {
        let value = property(input, key).unwrap_or(&Value::Null);
        if !value.is_null() && !value.is_string() {
            return None;
        }
        out[key] = value.clone();
    }
    Some(())
}
fn torrent(t: &Value) -> Option<Value> {
    let mut out = json!({});
    t.as_object()?;
    strings(t, &mut out, &["infoHash", "name", "magnet", "data"])?;
    if out["infoHash"].is_null() {
        out["infoHash"] = json!("")
    }
    out["fileIndexes"] = match property(t, "fileIndexes") {
        None | Some(Value::Null) => Value::Null,
        Some(v) => json!(
            v.as_array()?
                .iter()
                .map(number)
                .collect::<Option<Vec<_>>>()?
        ),
    };
    Some(out)
}
fn entry(v: &Value) -> Option<Value> {
    v.as_object()?;
    let mut out = json!({});
    strings(
        v,
        &mut out,
        &[
            "url",
            "fileName",
            "categoryId",
            "destinationDirectory",
            "description",
            "expectedSha256",
            "contentType",
        ],
    )?;
    if out["contentType"].is_null() {
        out.as_object_mut()?.remove("contentType");
    }
    for k in ["queueId", "requestedConnections"] {
        out[k] = json!(match property(v, k) {
            None => 0,
            Some(n) => number(n)?,
        });
    }
    for (k, default, allowed) in [
        (
            "startMode",
            "later",
            &["now", "startNow", "queue", "later"][..],
        ),
        (
            "conflictPolicy",
            "rename",
            &["rename", "fail", "overwrite"][..],
        ),
    ] {
        let value = match property(v, k) {
            None => default,
            Some(s) => s.as_str()?,
        };
        out[k] = json!(allowed.iter().find(|a| a.eq_ignore_ascii_case(value))?);
    }
    if let Some(t) = property(v, "torrent").filter(|v| !v.is_null()) {
        out["torrent"] = torrent(t)?;
    }
    Some(out)
}
pub(super) fn guid(s: &str) -> Option<uuid::Uuid> {
    let id = uuid::Uuid::parse_str(s).ok()?;
    (!id.is_nil() && s.eq_ignore_ascii_case(&id.to_string())).then_some(id)
}

pub(super) fn export(jobs: &[Value], pages: &Value) -> Result<Vec<Value>, String> {
    let mut rows = Vec::new();
    for j in jobs {
        if text(j, "url").trim().is_empty() || j["isRemote"] == true || j["addressHidden"] == true {
            continue;
        }
        let mut out = entry(j).ok_or("Invalid download in the Host snapshot.")?;
        out.as_object_mut().unwrap().remove("contentType");
        if !j["torrent"].is_null() {
            let id = text(j, "id");
            let key = guid(id)
                .map(|id| id.to_string())
                .unwrap_or_else(|| id.into());
            let t = &pages[key];
            let hash = text(&j["torrent"], "infoHash");
            if id.is_empty() || hash.is_empty() || !text(t, "infoHash").eq_ignore_ascii_case(hash) {
                return Err("Missing or mismatched torrent entry. No file was written.".into());
            }
            out["torrent"] = torrent(t).ok_or("Invalid torrent list entry.")?;
            // Runtime can return a null selection if it no longer has the
            // file table. Null means *all* on import, never a partial choice.
            if let (Some(count), Some(wanted)) = (
                j["torrent"]["fileCount"].as_u64(),
                j["torrent"]["wantedCount"].as_u64(),
            ) && count > 0
            {
                let selected = out["torrent"]["fileIndexes"].as_array();
                if selected.map_or(count, |indexes| indexes.len() as u64) != wanted {
                    return Err(
                        "Torrent file selection changed or is missing. No file was written.".into(),
                    );
                }
            }
        } else if j["handoffContentType"].is_string() {
            out["contentType"] = j["handoffContentType"].clone();
        }
        rows.push(out);
    }
    Ok(rows)
}
pub(super) fn parse(bytes: &[u8]) -> Result<Vec<Value>, String> {
    let rows: Vec<Value> = serde_json::from_slice(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes),
    )
    .map_err(|e| {
        format!(
            "The download list is not valid JSON (line {}, column {}).",
            e.line(),
            e.column()
        )
    })?;
    let mut entries = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let e = entry(row).ok_or_else(|| format!("Invalid download at entry {}.", i + 1))?;
        if !text(&e, "url").trim().is_empty() {
            entries.push(e)
        }
    }
    Ok(entries)
}
pub(super) fn is_torrent(e: &Value) -> bool {
    !e["torrent"].is_null()
        || text(e, "url")
            .trim_start()
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("magnet:"))
}
pub(super) fn web(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !url.chars().any(char::is_control)
        && !host.is_empty()
        && !host.contains(['@', '\\'])
        && !host.chars().any(char::is_whitespace)
}
pub(super) fn add(e: &Value) -> Value {
    let mut body = json!({"url":e["url"],"source":"import","rememberDestination":false,
        "connections":e["requestedConnections"].as_i64().filter(|n|*n>0)});
    for k in [
        "fileName",
        "categoryId",
        "destinationDirectory",
        "description",
        "queueId",
        "startMode",
        "conflictPolicy",
        "expectedSha256",
        "contentType",
    ] {
        body[k] = e[k].clone();
    }
    body
}

// TorrentListPaging.SizeOf counts UTF-16 code units, not bytes.
const PAGE: usize = 4 * 1024 * 1024;
fn size(v: &Value, keys: &[&str]) -> usize {
    keys.iter()
        .map(|k| text(v, k).encode_utf16().count() * 6)
        .sum()
}
pub(super) fn chunks(entries: Vec<Value>) -> VecDeque<Vec<Value>> {
    let mut pages = VecDeque::new();
    let mut page = Vec::new();
    let mut total = 0;
    for mut e in entries {
        let mut n = 512
            + size(
                &e,
                &[
                    "url",
                    "fileName",
                    "destinationDirectory",
                    "description",
                    "categoryId",
                    "expectedSha256",
                    "contentType",
                ],
            );
        if !e["torrent"].is_null() {
            let t = &mut e["torrent"];
            let base = 256
                + size(t, &["magnet", "name", "infoHash"])
                + 12 * t["fileIndexes"].as_array().map_or(0, Vec::len);
            if base + text(t, "data").len() > PAGE {
                t["data"] = Value::Null;
            }
            n += base + text(t, "data").len();
        }
        if !page.is_empty() && total + n > PAGE {
            pages.push_back(std::mem::take(&mut page));
            total = 0;
        }
        page.push(e);
        total += n;
    }
    if !page.is_empty() {
        pages.push_back(page);
    }
    pages
}

//! Clipboard addresses describe the current remote. They never open a connection.
use super::*;

fn escape(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

fn decode(part: &str) -> Option<String> {
    let mut result = Vec::new();
    let mut bytes = part.bytes();
    while let Some(b) = bytes.next() {
        result.push(if b == b'%' {
            let hi = (bytes.next()? as char).to_digit(16)?;
            let lo = (bytes.next()? as char).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            b
        });
    }
    String::from_utf8(result).ok()
}

fn path(input: &str, encoded: bool) -> Option<String> {
    if input == "/" {
        return Some("/".into());
    }
    let rest = input.strip_prefix('/')?;
    let mut result = String::new();
    for part in rest.trim_end_matches('/').split('/') {
        let part = if encoded {
            decode(part)?
        } else {
            part.to_owned()
        };
        if !leaf(&part) || part.chars().any(char::is_control) {
            return None;
        }
        result.push('/');
        result.push_str(&part);
    }
    Some(result)
}

fn escaped_path(path: &str) -> String {
    path.split('/').map(escape).collect::<Vec<_>>().join("/")
}

// Only the scheme, host and effective port identify an address. Never copy
// userinfo from an endpoint URL, or forward clipboard credentials to the Host.
struct Address {
    scheme: String,
    host: String,
    user: String,
    port: u16,
    default: u16,
    base: String,
}

fn authority(input: &str) -> Option<(&str, Option<u16>)> {
    let (host, port) = if let Some(rest) = input.strip_prefix('[') {
        let (ip, tail) = rest.split_once(']')?;
        ip.parse::<std::net::Ipv6Addr>().ok()?;
        (ip, tail)
    } else {
        input.split_at(input.find(':').unwrap_or(input.len()))
    };
    if host.is_empty()
        || host.contains(['@', '/', '\\', '?', '#', '[', ']'])
        || host.chars().any(char::is_control)
    {
        return None;
    }
    let port = if port.is_empty() {
        None
    } else {
        let digits = port.strip_prefix(':')?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(digits.parse::<u16>().ok().filter(|&p| p != 0)?)
    };
    Some((host, port))
}

fn split_url(input: &str) -> Option<(&str, &str, Option<u16>, &str)> {
    if input.contains(['?', '#', '\\']) || input.chars().any(char::is_control) {
        return None;
    }
    let (scheme, rest) = input.split_once("://")?;
    let (server, suffix) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (host, port) = authority(server.rsplit_once('@').map_or(server, |(_, host)| host))?;
    Some((
        scheme,
        host,
        port,
        if suffix.is_empty() { "/" } else { suffix },
    ))
}

impl Address {
    fn of(site: &Value) -> Option<Self> {
        let kind = text(site, "kind");
        let mut host = text(site, "host").trim();
        let mut scheme = kind.to_owned();
        let mut base = String::new();
        let mut user = "";
        let mut port = None;
        let mut default = 0;
        match kind {
            "sftp" | "ftp" => {
                user = text(site, "user");
                default = if kind == "sftp" {
                    22
                } else {
                    let tls = text(site, "tls");
                    if tls != "none" {
                        scheme = "ftps".into();
                    }
                    if tls == "implicit" { 990 } else { 21 }
                };
                port = Some(u16::try_from(num(site, "port").max(0)).ok()?).filter(|&p| p > 0);
            }
            "webdav" => {
                let (protocol, server, p, prefix) = split_url(text(site, "url").trim())?;
                scheme = protocol.to_ascii_lowercase();
                default = match scheme.as_str() {
                    "https" => 443,
                    "http" => 80,
                    _ => return None,
                };
                host = server;
                user = text(site, "user");
                port = p;
                base = path(prefix, true)?.trim_end_matches('/').to_owned();
            }
            "s3" | "drive" | "onedrive" | "dropbox" | "b2" => {
                let endpoint = text(site, "endpoint").trim();
                if kind == "s3" && !endpoint.is_empty() {
                    if endpoint.contains("://") {
                        (_, host, port, _) = split_url(endpoint)?;
                    } else {
                        (host, port) = authority(endpoint.trim_end_matches('/'))?;
                    }
                }
                if host.is_empty() {
                    host = name(site);
                }
            }
            _ => return None,
        }
        let host = if host.contains(':') {
            let ip = host
                .strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .unwrap_or(host);
            ip.parse::<std::net::Ipv6Addr>().ok()?;
            ip
        } else {
            authority(host)?.0
        };
        Some(Self {
            scheme,
            host: host.into(),
            user: user.into(),
            port: port.unwrap_or(default),
            default,
            base,
        })
    }

    fn format(&self, folder: &str) -> String {
        let mut out = format!("{}://", self.scheme);
        if !self.user.is_empty() {
            out.push_str(&escape(&self.user));
            out.push('@');
        }
        if self.host.contains(':') {
            out.push_str(&format!("[{}]", self.host));
        } else {
            out.push_str(&self.host);
        }
        if self.port != self.default {
            out.push_str(&format!(":{}", self.port));
        }
        out.push_str(&escaped_path(&self.base));
        if self.base.is_empty() || folder != "/" {
            out.push_str(&escaped_path(folder));
        }
        out
    }

    fn parse(&self, input: &str) -> Option<String> {
        let (scheme, host, port, suffix) = split_url(input)?;
        if !scheme.eq_ignore_ascii_case(&self.scheme)
            || !host.eq_ignore_ascii_case(&self.host)
            || port.unwrap_or(self.default) != self.port
        {
            return None;
        }
        let full = path(suffix, true)?;
        let relative = full.strip_prefix(&self.base)?;
        match relative {
            "" => Some("/".into()),
            p if p.starts_with('/') => Some(p.into()),
            _ => None,
        }
    }
}

fn pasted_path(site: &Value, input: &str) -> Option<String> {
    let line = input
        .split(['\r', '\n'])
        .map(str::trim)
        .find(|s| !s.is_empty())?;
    let line = line
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(line);
    if line.starts_with('/') {
        path(line, false)
    } else {
        Address::of(site)?.parse(line)
    }
}

impl Sites {
    pub(in crate::sites) fn can_address_action(&self, id: &str) -> bool {
        if !self.visible
            || !self.enabled()
            || self.id().is_empty()
            || self.modal()
            || self.pending.is_some()
            || !self.queue.is_empty()
            || self.grid_pressed()
            || self.address_bar_busy()
        {
            return false;
        }
        match id {
            "localCopyPath" => {
                self.two
                    && self.local_allowed()
                    && !self.has_second()
                    && !self.local_pending()
                    && self.local.ready
                    && full_path(&self.local.path)
            }
            "copyAddress" | "copyPath" | "pasteAddress" => {
                self.remote.ready
                    && self.remote.path.starts_with('/')
                    && (id != "pasteAddress" || self.remote.picked.is_empty())
                    && (id != "copyAddress" || Address::of(&self.site).is_some())
            }
            _ => false,
        }
    }

    fn copy_lines(&self, id: &str) -> Option<String> {
        let local = id == "localCopyPath";
        let pane = if local { &self.local } else { &self.remote };
        let folder = if local {
            pane.path.clone()
        } else {
            path(&pane.path, false)?
        };
        let mut lines = Vec::new();
        if pane.picked.is_empty() {
            lines.push(folder.clone());
        }
        for &i in &pane.picked {
            let n = name(pane.items.get(i)?);
            if !leaf(n) || n.chars().any(char::is_control) {
                return None;
            }
            lines.push(if local {
                if !local_leaf(n) {
                    return None;
                }
                Path::new(&folder).join(n).to_str()?.to_owned()
            } else {
                join(&folder, n)
            });
        }
        if id == "copyAddress" {
            let address = Address::of(&self.site)?;
            for line in &mut lines {
                *line = address.format(line);
            }
        }
        Some(lines.join(if id == "copyPath" { "\n" } else { "\r\n" }))
    }

    pub(in crate::sites) fn address_action(&mut self, id: &str) -> bool {
        if !matches!(
            id,
            "copyAddress" | "copyPath" | "localCopyPath" | "pasteAddress"
        ) {
            return false;
        }
        if !self.can_address_action(id) {
            return true;
        }
        if id == "pasteAddress" {
            self.review_address(mdshared_ui::platform::clipboard_text().as_deref());
            return true;
        }
        self.notice = match self.copy_lines(id) {
            None => "Refresh and select the items again.",
            Some(lines) if !mdshared_ui::platform::set_clipboard_text(&lines) => {
                "Could not copy to the clipboard."
            }
            Some(lines) => match (id == "copyAddress", lines.contains('\n')) {
                (true, true) => "Addresses copied.",
                (true, false) => "Address copied.",
                (false, true) => "Paths copied.",
                (false, false) => "Path copied.",
            },
        }
        .into();
        true
    }

    fn review_address(&mut self, input: Option<&str>) {
        let Some(folder) = input.and_then(|s| pasted_path(&self.site, s)) else {
            self.notice = "Copy a folder path or an address of this remote.".into();
            return;
        };
        let label = if self.managed() {
            format!(
                "Review folder on {} via {}",
                name(&self.site),
                self.machine()
            )
        } else {
            format!("Review folder on {}", name(&self.site))
        };
        self.single(Dialog::Path, "pastedPath", &label, &folder);
        self.target = self.address_target();
    }

    fn address_target(&self) -> Value {
        json!([
            identity(&self.site),
            name(&self.site),
            self.managed(),
            self.machine()
        ])
    }

    pub(super) fn pasted_address_submit(&mut self, id: &str) -> bool {
        if id != "submit"
            || self.dialog != Dialog::Path
            || !self.fields.first().is_some_and(|f| f.key == "pastedPath")
        {
            return false;
        }
        if !self.enabled()
            || self.id().is_empty()
            || !self.remote.ready
            || self.target != self.address_target()
            || !self.queue.is_empty()
        {
            self.reset_dialog();
            self.notice = "Remote changed. Review the address again.".into();
        } else if let Some(folder) = path(self.value("pastedPath"), false) {
            self.reset_dialog();
            self.browse(&folder, false);
        } else {
            self.notice = "Enter a folder path starting with /.".into();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn browser() -> Sites {
        let mut s = Sites {
            visible: true,
            two: true,
            site: json!({"kind":"sftp","id":"a","host":"[fe80::1]","port":2222,
                "user":"a@b","password":"never","name":"NAS"}),
            hello: json!({"capabilities":["sites","folderPicker"],"hostKind":"windows"}),
            ..Default::default()
        };
        s.remote.ready = true;
        s.remote.path = "/my files".into();
        s.remote.items = vec![json!({"name":"a#b"}), json!({"name":"ç%"})];
        s
    }

    #[test]
    fn copy_remote_folder_and_selection_round_trip_without_passwords() {
        let mut s = browser();
        assert_eq!(s.copy_lines("copyPath").unwrap(), "/my files");
        assert_eq!(
            s.copy_lines("copyAddress").unwrap(),
            "sftp://a%40b@[fe80::1]:2222/my%20files"
        );
        s.remote.picked.extend([0, 1]);
        assert!(!s.can_address_action("pasteAddress"));
        assert_eq!(
            s.copy_lines("copyPath").unwrap(),
            "/my files/a#b\n/my files/ç%"
        );
        let lines = s.copy_lines("copyAddress").unwrap();
        assert_eq!(
            lines,
            "sftp://a%40b@[fe80::1]:2222/my%20files/a%23b\r\nsftp://a%40b@[fe80::1]:2222/my%20files/%C3%A7%25"
        );
        assert_eq!(pasted_path(&s.site, &lines).unwrap(), "/my files/a#b");
        assert_eq!(
            pasted_path(&s.site, lines.lines().last().unwrap()).unwrap(),
            "/my files/ç%"
        );
        s.remote.picked.insert(2);
        assert!(s.copy_lines("copyPath").is_none());
        s.remote.items.push(json!({"name":"broken\nline"}));
        assert!(s.copy_lines("copyAddress").is_none());
    }

    #[test]
    fn paste_checks_effective_port_dav_root_and_decoded_segments() {
        let site = json!({"kind":"webdav","url":"https://server:8443/my%20dav/","user":"me"});
        let address = Address::of(&site).unwrap();
        assert_eq!(address.format("/"), "https://me@server:8443/my%20dav");
        assert_eq!(
            address.parse("HTTPS://SERVER:8443/my%20dav/docs").unwrap(),
            "/docs"
        );
        for input in [
            "https://server/my%20dav/docs",
            "http://server:8443/my%20dav",
            "https://other:8443/my%20dav",
            "https://server:8443/my%20dav2/docs",
            "https://server:8443/my%20dav/%2e%2e",
            "https://server:8443/my%20dav/a%2fb",
            "https://server:8443/my%20dav/%0a",
            "https://server:8443/my%20dav/%ff",
            "/../docs",
            "//other/docs",
            "/bad\\path",
            "relative",
        ] {
            assert!(pasted_path(&site, input).is_none(), "{input}");
        }
        assert_eq!(
            pasted_path(&site, "\n \"/my%20files/\" ").unwrap(),
            "/my%20files"
        );
        for (tls, scheme, port) in [
            ("none", "ftp", 21),
            ("explicit", "ftps", 21),
            ("implicit", "ftps", 990),
        ] {
            let ftp =
                Address::of(&json!({"kind":"ftp","host":"nas","tls":tls,"port":port})).unwrap();
            assert_eq!(ftp.format("/"), format!("{scheme}://nas/"));
            assert_eq!(
                ftp.parse(&format!("{scheme}://nas:{port}/x")).unwrap(),
                "/x"
            );
        }
    }

    #[test]
    fn cloud_addresses_use_the_site_name_or_endpoint_without_embedded_credentials() {
        let drive = Address::of(&json!({"kind":"drive","name":"My Drive"})).unwrap();
        assert_eq!(drive.format("/photos"), "drive://My Drive/photos");
        assert_eq!(drive.parse("drive://My Drive/photos").unwrap(), "/photos");
        let s3 = Address::of(&json!({"kind":"s3","endpoint":"https://user:secret@store.example/"}))
            .unwrap();
        assert_eq!(s3.format("/bucket"), "s3://store.example/bucket");
    }

    #[test]
    fn paste_only_browses_the_reviewed_path_on_explicit_submit() {
        let mut s = browser();
        s.hello["managed"] = json!(true);
        assert!(s.can_address_action("pasteAddress"));
        s.review_address(Some("sftp://[fe80::1]/wrong-port"));
        assert!(!s.modal());
        s.review_address(Some("/media"));
        assert!(s.next_command().is_none());
        assert_eq!(s.value("pastedPath"), "/media");
        assert!(!s.can_address_action("copyPath"));
        assert!(s.action("sites.cancel").is_none());
        assert!(s.next_command().is_none());
        s.review_address(Some("/media"));
        s.set_field("pastedPath", "/../bad");
        assert!(s.action("sites.submit").is_none());
        assert!(s.modal());
        s.set_field("pastedPath", "/edited");
        let (kind, body) = s.action("sites.submit").unwrap();
        assert_eq!(kind, "sites.browse");
        assert_eq!(body["path"], "/edited");
        assert_eq!(body["id"], "a");
    }

    #[test]
    fn paste_review_expires_on_endpoint_change() {
        let mut s = browser();
        s.review_address(Some("/docs"));
        s.site["host"] = json!("other");
        assert!(s.action("sites.submit").is_none());
        assert!(!s.modal());
        assert!(s.queue.is_empty());
    }

    #[test]
    fn local_paths_use_displayed_folder_and_never_a_managed_or_second_pane() {
        let mut s = browser();
        let folder = if cfg!(windows) { r"C:\Files" } else { "/Files" };
        s.local.path = folder.into();
        s.local.ready = true;
        assert!(s.can_address_action("localCopyPath"));
        assert_eq!(s.copy_lines("localCopyPath").unwrap(), folder);
        s.local.items = vec![json!({"name":"file","path":"/unrelated"})];
        s.local.picked.insert(0);
        assert_eq!(
            s.copy_lines("localCopyPath").unwrap(),
            Path::new(folder).join("file").to_str().unwrap()
        );
        s.hello["managed"] = json!(true);
        assert!(!s.can_address_action("localCopyPath"));
        assert!(s.can_address_action("copyAddress"));
        s.hello["managed"] = json!(false);
        s.second.site = json!({"id":"b"});
        assert!(!s.can_address_action("localCopyPath"));
        s.hello["capabilities"] = json!([]);
        assert!(!s.can_address_action("copyAddress"));
    }
}

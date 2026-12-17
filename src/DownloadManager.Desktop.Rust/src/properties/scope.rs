use super::{Value, text};

#[derive(Default, PartialEq)]
enum Style {
    Windows,
    Unix,
    #[default]
    Either,
}

fn style(path: &str) -> Style {
    match path.as_bytes() {
        [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic() => Style::Windows,
        [b'/', ..] if !path.starts_with("//") => Style::Unix,
        _ => Style::Either,
    }
}

#[derive(Default)]
pub(super) struct Scope {
    pub managed: bool,
    pub name: String,
    pub program: bool,
    pub actions: bool,
    style: Style,
}

impl Scope {
    pub fn new(hello: &Value, settings: &Value) -> Self {
        // Managed.bind marks even a Windows bridge. A remote:// job on this PC
        // is unrelated to the connection's authority.
        let managed = hello["managed"] == true
            || hello["hostKind"] == "server"
            || cfg!(windows) && hello["hostKind"] == "linux";
        let allows = |cap: &str| {
            !managed
                || hello["capabilities"]
                    .as_array()
                    .is_some_and(|caps| caps.iter().any(|v| v == cap))
        };
        let style = match style(text(settings, "defaultDownloadDirectory").trim()) {
            Style::Either => match text(hello, "hostKind") {
                "windows" => Style::Windows,
                "server" | "linux" => Style::Unix,
                _ => Style::Either,
            },
            known => known,
        };
        Self {
            managed,
            name: hello["serverName"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("the server")
                .into(),
            program: allows("programSettings"),
            actions: allows("completionActions"),
            style,
        }
    }

    pub fn validate(&self, value: &str) -> Result<(), &'static str> {
        if self.managed {
            let actual = style(value);
            if actual == Style::Either
                || (self.style != Style::Either && self.style != actual)
                || value.contains('\0')
                || value.ends_with('/')
            {
                return Err("Enter a full program path on the server, outside network shares.");
            }
            if actual == Style::Windows && !value.to_ascii_lowercase().ends_with(".exe") {
                return Err("Enter the full path of an .exe file on the server.");
            }
        } else {
            let path = std::path::Path::new(value);
            #[cfg(windows)]
            if !path.is_absolute()
                || !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                || !path.is_file()
            {
                return Err("Choose an absolute path to an existing .exe file.");
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if !path.is_absolute()
                    || !path
                        .metadata()
                        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                {
                    return Err("Choose an existing executable file using its full path.");
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CANCEL, Page, Properties};
    use super::*;
    use serde_json::json;

    #[test]
    fn managed_paths_follow_server_folder_then_host_kind_without_local_probes() {
        let hello = json!({"managed":true,"hostKind":"server","capabilities":["programSettings"]});
        let unix = Scope::new(&hello, &Value::Null);
        let windows = Scope::new(&hello, &json!({"defaultDownloadDirectory":"X:/Downloads"}));
        for path in [
            "",
            "done",
            "//share/done",
            r"\\host\share\done.exe",
            "C:done.exe",
        ] {
            assert!(unix.validate(path).is_err());
            assert!(windows.validate(path).is_err());
        }
        assert!(unix.validate("/opt/not-installed-here").is_ok());
        assert!(unix.validate("X:/done.exe").is_err());
        assert!(windows.validate("/opt/done").is_err());
        assert!(windows.validate("X:/done.cmd").is_err());
        assert!(windows.validate(r"X:\Tools\Done.EXE").is_ok());
    }

    #[test]
    fn managed_permissions_are_independent_and_denied_values_round_trip() {
        let job = json!({"id":"a","completionOptions":{"programPath":"legacy.cmd","openFile":true,
            "systemAction":"shutdown","forceSystemAction":true}});
        let mut d = Properties::default();
        let mut hello = json!({"managed":true,"hostKind":"windows"});
        d.open_for("properties", &job, &Value::Null, &hello);
        for id in [
            "properties.program",
            "properties.system",
            "properties.force",
            "properties.openFile",
        ] {
            d.action(id);
            assert!(d.menu.is_none());
        }
        assert!(d.form.force && d.form.open_file);
        assert!(d.update().unwrap().get("completionOptions").is_none());
        d.action(CANCEL);
        hello["capabilities"] = json!(["programSettings"]);
        d.open_for("properties", &job, &Value::Null, &hello);
        assert!(d.update().is_err());
        d.field.field_mut().set_text(" X:/tools/done.exe ");
        d.action("properties.force");
        d.action("properties.openFile");
        let mut expected = job["completionOptions"].clone();
        expected["programPath"] = json!("X:/tools/done.exe");
        assert_eq!(d.update().unwrap()["completionOptions"], expected);
        d.action(CANCEL);
        hello["capabilities"] = json!(["completionActions"]);
        d.open_for("properties", &job, &Value::Null, &hello);
        assert!(d.update().is_err());
        d.action("properties.system");
        d.action("properties.pick.0");
        d.action("properties.openFile");
        assert_eq!(
            d.update().unwrap()["completionOptions"],
            json!({"programPath":"legacy.cmd",
            "openFile":false,"systemAction":"none","forceSystemAction":false})
        );
    }

    #[test]
    fn managed_completion_and_package_default_to_close_and_reject_local_actions() {
        let hello =
            json!({"managed":true,"hostKind":"windows","capabilities":["completionActions"]});
        let job = json!({"id":"a","state":"completed","finalFilePath":"C:/file.exe"});
        let mut d = Properties::default();
        d.open_for("completion", &job, &json!({"revision":2}), &hello);
        assert_eq!(d.focus, CANCEL);
        for action in ["open", "openWith", "folder", "hide", "delete", "confirm"] {
            assert!(d.action(&format!("properties.{action}")).is_none());
            assert!(d.page == Page::Complete);
        }
        d.action(CANCEL);
        let other = json!({"id":"b","state":"completed"});
        d.open_package_for(
            &json!({"jobIds":["a","b"]}),
            &[job, other],
            &Value::Null,
            &hello,
        );
        assert!(d.page == Page::Package);
        assert_eq!(d.focus, CANCEL);
        assert!(d.action("properties.folder").is_none());
    }
}

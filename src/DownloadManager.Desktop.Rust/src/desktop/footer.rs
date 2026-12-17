use super::{Desktop, Value, json};

#[derive(Default)]
pub(super) struct Space {
    request: Option<String>,
    folder: String,
    text: String,
}

fn path(settings: &Value) -> Option<&str> {
    let path = settings["defaultDownloadDirectory"].as_str()?;
    if cfg!(unix) && path.starts_with('/') && !path.starts_with("//") {
        return Some(path);
    }
    let drive = path.as_bytes();
    (drive.len() >= 3
        && drive[0].is_ascii_alphabetic()
        && drive[1] == b':'
        && matches!(drive[2], b'\\' | b'/'))
    .then_some(path)
}

impl Desktop {
    // A snapshot on connect, settings changes and completion. No idle timer.
    pub(super) fn measure_footer(&mut self) {
        let Some(folder) = path(&self.settings)
            .filter(|_| self.online && !self.managed.remote() && crate::local_desktop(&self.hello))
        else {
            self.disk = Space::default();
            return;
        };
        if self.disk.folder == folder && self.disk.request.is_some() {
            return;
        }
        let request = self
            .client
            .as_ref()
            .and_then(|client| client.send("folders.space", json!({"paths":[folder]}), true));
        self.disk = Space {
            request,
            folder: folder.to_owned(),
            text: String::new(),
        };
    }
}

impl Space {
    pub(super) fn label(&self, settings: &Value, managed: bool) -> &str {
        if !managed && path(settings) == Some(&self.folder) {
            &self.text
        } else {
            ""
        }
    }
    pub(super) fn receive(&mut self, msg: &Value) -> bool {
        let Some(id) = self.request.as_deref() else {
            return false;
        };
        if msg["replyTo"] != id {
            return false;
        }
        self.request = None;
        let body = &msg["payload"];
        if msg["type"] == "folders.spaceResult"
            && body["ok"] == true
            && let Some(row) = body["folders"]
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["path"] == self.folder))
            && row["insideContainer"] != true
            && let Some(bytes) = row["freeBytes"].as_u64()
        {
            self.text = format!(
                "{}{} free",
                if self.folder.starts_with('/') {
                    String::new()
                } else {
                    format!("{} ", &self.folder[..2])
                },
                crate::list::format_bytes(bytes as f64, false)
            );
        }
        true
    }
}

#[test]
fn space_is_bound_to_the_local_destination_and_request() {
    let settings = json!({"defaultDownloadDirectory":r"D:\Downloads"});
    let mut space = Space {
        folder: path(&settings).unwrap().into(),
        request: Some("footer".into()),
        text: String::new(),
    };
    let mut msg = json!({"replyTo":"add","type":"folders.spaceResult","payload":{"ok":true,"folders":[{"path":space.folder,"freeBytes":0}]}});
    assert!(!space.receive(&msg));
    msg["replyTo"] = json!("footer");
    assert!(space.receive(&msg));
    assert_eq!(space.label(&settings, false), "D: 0 B free");
    assert_eq!(space.label(&settings, true), "");
    assert_eq!(
        space.label(&json!({"defaultDownloadDirectory":r"E:\Downloads"}), false),
        ""
    );
    assert!(path(&json!({"defaultDownloadDirectory":r"\\server\folder"})).is_none());
    assert!(!space.receive(&msg));
}

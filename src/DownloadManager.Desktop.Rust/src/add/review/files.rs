//! Known magnet files are selected by provider ID; a .torrent's local
//! enumeration IDs have no meaning to a provider, so use path and size.
use super::*;

const PAGE: usize = 4;

struct File {
    id: String,
    path: String,
    size: u64,
    selected: bool,
}

pub(in crate::add) struct TorrentFiles {
    by_path: bool,
    files: Vec<File>,
    confirmed: bool,
    later: bool,
}

impl TorrentFiles {
    pub(super) fn read(result: &Value) -> Option<Self> {
        let by_path = result["kind"] == "torrentFile";
        let mut seen = HashSet::new();
        let files: Vec<_> = result["files"]
            .as_array()?
            .iter()
            .filter_map(|file| {
                if file["selectable"] != true || file["infected"] == true {
                    return None;
                }
                let path = file["relativePath"].as_str()?;
                let id = file["fileId"].as_str().unwrap_or_default();
                let size = file["size"].as_i64()?.try_into().ok()?;
                if path.trim().is_empty()
                    || path.chars().any(char::is_control)
                    || (!by_path && id.trim().is_empty())
                    || !seen.insert(if by_path { path } else { id })
                {
                    return None;
                }
                Some(File {
                    id: id.into(),
                    path: path.into(),
                    size,
                    selected: true,
                })
            })
            .collect();
        (!files.is_empty()).then_some(Self {
            by_path,
            confirmed: files.len() == 1,
            files,
            later: false,
        })
    }

    fn count(&self) -> usize {
        self.files.iter().filter(|f| f.selected).count()
    }

    pub(super) fn restore_selection(&mut self, old: &Self) {
        self.later = old.later;
        let selected: HashSet<_> = old
            .files
            .iter()
            .filter(|f| f.selected)
            .map(|f| {
                (
                    if old.by_path { "" } else { f.id.as_str() },
                    f.path.as_str(),
                    f.size,
                )
            })
            .collect();
        for file in &mut self.files {
            file.selected = self.by_path == old.by_path
                && selected.contains(&(
                    if self.by_path { "" } else { file.id.as_str() },
                    file.path.as_str(),
                    file.size,
                ));
        }
        // Even a one-file refresh needs confirmation when a previously
        // selected file disappeared or its provider ID was reused.
        self.confirmed = old.later || (old.confirmed && self.count() == selected.len());
    }

    pub(super) fn summary(&self) -> String {
        if self.later {
            return "Choose files later · Change…".into();
        }
        format!(
            "{} · {} of {} selected",
            if self.confirmed {
                "Change files…"
            } else {
                "Choose files…"
            },
            self.count(),
            self.files.len()
        )
    }

    pub(super) fn write(&self, body: &mut Value) {
        if self.later {
            body["selection"] = json!("ask");
            return;
        }
        body["selection"] = json!("chosen");
        let picked = self.files.iter().filter(|f| f.selected);
        if self.by_path {
            body["filePaths"] = Value::Array(
                picked
                    .map(|f| json!({"path":f.path,"size":f.size}))
                    .collect(),
            );
        } else {
            body["fileIds"] = Value::Array(picked.map(|f| json!(f.id)).collect());
        }
    }
}

impl Add {
    pub(in crate::add) fn valid_file_choices(&mut self) -> bool {
        if let Some(i) = self.rows.iter().position(|r| {
            r.selected
                && !r.accepted
                && r.files
                    .as_ref()
                    .is_some_and(|f| !f.confirmed || (!f.later && f.count() == 0))
        }) {
            self.show_link(i);
            self.files_action("open");
            self.notice = "Confirm files or choose them later.".into();
            return false;
        }
        true
    }

    pub(super) fn files_action(&mut self, command: &str) {
        let review = &mut self.review_state;
        let Some(files) = self
            .rows
            .get_mut(review.index)
            .filter(|r| !r.accepted)
            .and_then(|r| r.files.as_mut())
        else {
            return;
        };
        if command == "open" {
            review.panel = Panel::Files;
            review.file_page = 0;
            self.control = Some("add.review.files.back".into());
            return;
        }
        if review.panel != Panel::Files {
            return;
        }
        match command {
            "prev" => review.file_page = review.file_page.saturating_sub(1),
            "next" if (review.file_page + 1) * PAGE < files.files.len() => review.file_page += 1,
            "back" | "done" | "later" => {
                if command == "done" && files.count() == 0 {
                    return;
                }
                if command != "back" {
                    files.confirmed = true;
                    files.later = command == "later";
                    self.notice.clear();
                }
                review.panel = Panel::Links;
                self.control = Some("add.review.files.open".into());
            }
            "toggle" => {
                let all = files.count() != files.files.len();
                for file in &mut files.files {
                    file.selected = all;
                }
                files.later = false;
                files.confirmed = false;
            }
            _ => {
                if let Ok(index) = command.parse::<usize>()
                    && let Some(file) = files.files.get_mut(index)
                {
                    file.selected = !file.selected;
                    files.later = false;
                    files.confirmed = false;
                }
            }
        }
    }

    pub(super) fn draw_files(&self, ui: &mut Form<'_, '_>, card: Rect, s: f32) {
        let index = self.review_state.index;
        let Some(files) = self.rows.get(index).and_then(|r| r.files.as_ref()) else {
            return;
        };
        let w = card.w - 20.;
        let r = |x, y, width| Rect::new(card.x + 10. + x, card.y + y * s, width, 24. * s);
        let n = files.files.len();
        let count = files.count();
        let start = self.review_state.file_page * PAGE;
        ui.label(
            r(0., 4., w - 390.),
            &format!("Link {} · {count}/{n} selected", index + 1),
        );
        ui.button(
            r(w - 386., 4., 72.),
            "add.review.files.toggle",
            if count == n { "None" } else { "All" },
            false,
        );
        ui.button(r(w - 308., 4., 82.), "add.review.files.back", "Back", false);
        ui.button(
            r(w - 220., 4., 110.),
            "add.review.files.later",
            "Choose later",
            false,
        );
        ui.button(
            r(w - 104., 4., 104.),
            if count > 0 {
                "add.review.files.done"
            } else {
                ""
            },
            "Use selected",
            true,
        );
        for (pos, file) in files.files.iter().skip(start).take(PAGE).enumerate() {
            let label = file.path.split(['?', '#']).next().unwrap_or_default();
            ui.check(
                r(0., 33. + 27. * pos as f32, w - 86.),
                &format!("add.review.files.{}", start + pos),
                &format!("{label} · {} bytes", file.size),
                file.selected,
            );
        }
        ui.label(
            r(w - 78., 44., 78.),
            &format!("{}–{}/{}", start + 1, (start + PAGE).min(n), n),
        );
        ui.button(
            r(w - 78., 80., 34.),
            if start > 0 {
                "add.review.files.prev"
            } else {
                ""
            },
            "‹",
            false,
        );
        ui.button(
            r(w - 38., 80., 34.),
            if start + PAGE < n {
                "add.review.files.next"
            } else {
                ""
            },
            "›",
            false,
        );
    }
}

//! Known magnet files are selected by provider ID; a .torrent's local
//! enumeration IDs have no meaning to a provider, so use path and size.
use super::*;
use crate::provider::tree::Tree;

const STEP: f32 = 25.;

pub(in crate::add) struct TorrentFiles {
    by_path: bool,
    tree: Tree,
    // Keep the exact wire path, independent of display and folder splitting.
    identity: HashMap<String, (String, u64)>,
    confirmed: bool,
    later: bool,
}

impl TorrentFiles {
    pub(super) fn read(result: &Value) -> Option<Self> {
        let by_path = result["kind"] == "torrentFile";
        let files = result["files"].as_array()?;
        if files.is_empty() || !files.iter().any(Value::is_object) {
            return None;
        }
        let key = |file: &Value| {
            file[if by_path { "relativePath" } else { "fileId" }]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        // Ambiguous IDs must not make a disabled entry selectable by alias.
        let mut seen = HashSet::new();
        let mut duplicates = HashSet::new();
        for file in files {
            let id = key(file);
            if !seen.insert(id.clone()) {
                duplicates.insert(id);
            }
        }
        let mut identity = HashMap::new();
        let mut display = Vec::with_capacity(files.len());
        for file in files {
            let id = key(file);
            let path = file["relativePath"].as_str().unwrap_or_default();
            let label = path.split(['?', '#']).next().unwrap_or_default();
            let size = file["size"].as_i64().and_then(|s| u64::try_from(s).ok());
            let valid = !path.chars().any(char::is_control)
                && !label.trim_matches(['/', '\\', ' ']).is_empty();
            if valid
                && !id.trim().is_empty()
                && !duplicates.contains(&id)
                && file["selectable"] == true
                && file["infected"] != true
                && let Some(size) = size
            {
                identity.insert(id.clone(), (path.to_owned(), size));
            }
            display.push(json!({
                "relativePath": if valid { label } else { "" },
                "fileId": id, "size": size, "infected": file["infected"],
                "selectable": identity.contains_key(&id)
            }));
        }
        let tree = Tree::new(&display, None);
        Some(Self {
            by_path,
            confirmed: files.len() == 1 && tree.selectable == 1,
            tree,
            identity,
            later: false,
        })
    }

    fn count(&self) -> usize {
        self.tree.nodes.iter().filter(|n| n.checked).count()
    }

    fn input(&mut self, rect: Rect, event: &Event, ctrl: bool) -> bool {
        let dragged = self.tree.input(rect, event, ctrl);
        if dragged && matches!(event, Event::PointerMove { .. }) {
            self.confirmed = false;
            self.later = false;
        }
        dragged
    }

    pub(super) fn available(&self) -> bool {
        self.tree.selectable > 0
    }

    pub(super) fn restore_selection(&mut self, old: &Self) {
        self.later = old.later;
        let selected: HashSet<_> = old.tree.chosen().into_iter().collect();
        for node in &mut self.tree.nodes {
            node.checked = self.by_path == old.by_path
                && node.id.as_deref().is_some_and(|id| {
                    selected.contains(id) && self.identity.get(id) == old.identity.get(id)
                });
        }
        // Even a one-file refresh needs confirmation when a previously
        // selected file disappeared or its provider ID was reused.
        self.confirmed = old.later || (old.confirmed && self.count() == selected.len());
    }

    pub(in crate::add) fn summary(&self) -> String {
        if !self.available() {
            return "No selectable files · View files…".into();
        }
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
            self.tree.selectable
        )
    }

    pub(super) fn write(&self, body: &mut Value) {
        if self.later {
            body["selection"] = json!("ask");
            return;
        }
        body["selection"] = json!("chosen");
        let picked = self.tree.chosen();
        if self.by_path {
            body["filePaths"] = Value::Array(
                picked
                    .into_iter()
                    .map(|id| json!({"path":id,"size":self.identity[id].1}))
                    .collect(),
            );
        } else {
            body["fileIds"] = json!(picked);
        }
    }
}

impl Add {
    pub(in crate::add) fn files_event<M: 'static>(
        &mut self,
        cx: &mut Cx<'_, M>,
        event: &Event,
    ) -> bool {
        let review = &mut self.review_state;
        let Some(rect) = review.file_rect else {
            return false;
        };
        let Some(files) = self
            .rows
            .get_mut(review.index)
            .and_then(|r| r.files.as_mut())
        else {
            return false;
        };
        let hit = |x, y| {
            self.tab_order
                .iter()
                .find_map(|(target, bounds)| match target {
                    Target::Control(id) if rect.contains(x, y) && bounds.contains(x, y) => {
                        Some(id.clone())
                    }
                    _ => None,
                })
        };
        let dragged = files.input(rect, event, cx.mods().ctrl);
        match *event {
            Event::Press {
                x,
                y,
                button: Button::Left,
                ..
            } if rect.contains(x, y) => {
                // Own the click pair so a marquee release can't also toggle a leaf.
                let action = hit(x, y);
                review.file_press = Some(action.clone().unwrap_or_default());
                if let Some(action) = action {
                    self.focus(cx, Target::Control(action));
                }
            }
            Event::Release {
                x,
                y,
                button: Button::Left,
            } if review.file_press.is_some() => {
                let pressed = review.file_press.take();
                if !dragged && pressed == hit(x, y) {
                    self.pending_action = pressed;
                }
            }
            Event::PointerMove { .. } if dragged => {}
            Event::PressLost { .. } | Event::Focus(false) | Event::Scale(_) => {
                review.file_press = None;
                cx.request_redraw_all();
                return false;
            }
            Event::Wheel { dy, .. } if dy != 0. => {
                files.tree.scroll = (files.tree.scroll - dy.signum() * STEP).max(0.);
            }
            _ => return false,
        }
        cx.request_redraw_all();
        true
    }

    pub(in crate::add) fn valid_file_choices(&mut self) -> bool {
        if let Some(i) = self.rows.iter().position(|r| {
            r.selected
                && !r.accepted
                && r.via != Route::LocalMagnet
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
            review.file_rect = None;
            review.file_press = None;
            files.tree.scroll = 0.;
            self.control = Some("add.review.files.back".into());
            return;
        }
        if review.panel != Panel::Files {
            return;
        }
        match command {
            "prev" | "next" => {
                let page = review.file_rect.map_or(STEP, |r| r.h);
                let delta = if command == "prev" { -page } else { page };
                files.tree.scroll = (files.tree.scroll + delta).max(0.);
            }
            "back" | "done" | "later" => {
                if (command == "done" && files.count() == 0)
                    || (command == "later" && !files.available())
                {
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
            "toggle" if files.available() => {
                let all = files.count() != files.tree.selectable;
                files.tree.action(if all { "all" } else { "none" }, None);
                files.later = false;
                files.confirmed = false;
            }
            _ => {
                let Some((cmd, index)) = command.split_once(':') else {
                    return;
                };
                let Ok(i) = index.parse::<usize>() else {
                    return;
                };
                let Some(node) = files.tree.nodes.get(i) else {
                    return;
                };
                if cmd == "fold" && node.folder {
                    files.tree.action(cmd, Some(i));
                } else if cmd == "tick" && files.tree.counts(i).1 > 0 {
                    files.tree.action(cmd, Some(i));
                    files.later = false;
                    files.confirmed = false;
                }
            }
        }
    }

    pub(super) fn draw_files(&mut self, ui: &mut Form<'_, '_>, card: Rect, s: f32) {
        let index = self.review_state.index;
        let Some(files) = self.rows.get_mut(index).and_then(|r| r.files.as_mut()) else {
            return;
        };
        let w = card.w - 20.;
        let r = |x, y, width| Rect::new(card.x + 10. + x, card.y + y * s, width, 24. * s);
        let n = files.tree.selectable;
        let count = files.count();
        ui.label(
            r(0., 4., w - 390.),
            &format!("Link {} · {count}/{n} selected", index + 1),
        );
        ui.button(
            r(w - 386., 4., 72.),
            if n > 0 { "add.review.files.toggle" } else { "" },
            if count == n { "None" } else { "All" },
            false,
        );
        ui.button(r(w - 308., 4., 82.), "add.review.files.back", "Back", false);
        ui.button(
            r(w - 220., 4., 110.),
            if n > 0 { "add.review.files.later" } else { "" },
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
        let tree = &mut files.tree;
        let visible = tree.visible();
        let rows = visible.len();
        let page = ((110. * s / STEP).floor() as usize).max(1);
        let start = ((tree.scroll / STEP) as usize).min(rows.saturating_sub(page));
        tree.scroll = start as f32 * STEP;
        let rect = Rect::new(
            card.x + 10.,
            card.y + 32. * s,
            (w - 86.).max(0.),
            page as f32 * STEP,
        );
        self.review_state.file_rect = Some(rect);
        let clip = ui.p.clip(rect);
        for (pos, &i) in visible.iter().skip(start).take(page).enumerate() {
            let node = &tree.nodes[i];
            let x = rect.x + 12. * node.depth.min(7) as f32;
            let y = rect.y + pos as f32 * STEP;
            if node.folder {
                let arrow = Rect::new(x, y, 16., STEP);
                ui.p.text_center(
                    Face::Semibold,
                    14.,
                    arrow,
                    if node.folded { "›" } else { "⌄" },
                    ui.pal.text,
                );
                ui.register(arrow, &format!("add.review.files.fold:{i}"));
            }
            let (chosen, total) = tree.counts(i);
            let mark = Rect::new(x + 17., y + 6., 13., 13.);
            if chosen == 0 {
                ui.p.frame(
                    mark,
                    2.,
                    if total > 0 { ui.pal.field } else { ui.pal.pane },
                    ui.pal.faint,
                );
            } else {
                ui.p.rbox(mark, 2., ui.pal.accent);
                ui.p.text_center(
                    Face::Semibold,
                    12.,
                    mark,
                    if chosen == total { "✓" } else { "−" },
                    ui.pal.on_accent,
                );
            }
            let label = if node.note.is_empty() {
                node.name.clone()
            } else {
                format!("{} · {}", node.note, node.name)
            };
            let size = format!("{} bytes", node.size);
            let width = ui.p.measure(Face::Ui, 12., &size);
            ui.p.text(
                Face::Ui,
                13.,
                x + 38.,
                mark.cy(),
                &label,
                if total > 0 { ui.pal.text } else { ui.pal.muted },
                (rect.right() - x - 46. - width).max(0.),
            );
            ui.p.text_right(Face::Ui, 12., rect.right(), mark.cy(), &size, ui.pal.muted);
            if total > 0 {
                ui.register(
                    Rect::new(x + 16., y, (rect.right() - x - 16.).max(0.), STEP),
                    &format!("add.review.files.tick:{i}"),
                );
            }
        }
        if let Some(region) = tree.region() {
            ui.p.fill_a(region, ui.pal.accent, 0.22);
        }
        ui.p.restore(clip);
        ui.label(
            r(w - 78., 44., 78.),
            &format!("{}–{}/{}", start + 1, (start + page).min(rows), rows),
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
            if start + page < rows {
                "add.review.files.next"
            } else {
                ""
            },
            "›",
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marquee_and_folder_actions_only_select_available_descendants() {
        let mut files = TorrentFiles::read(&json!({"kind":"magnet","files":[
            {"fileId":"b","relativePath":"root/sub/b","size":8,"selectable":true},
            {"fileId":"bad","relativePath":"root/sub/c","size":1,"selectable":true,"infected":true},
            {"fileId":"a","relativePath":"root/sub/a","size":2,"selectable":true}
        ]}))
        .unwrap();
        assert_eq!(files.tree.nodes[4].note, "Infected");
        assert_eq!(files.tree.counts(4), (0, 0));
        files.confirmed = true;
        files.later = true;
        let rect = Rect::new(10., 20., 300., 125.);
        for (y, ctrl, count) in [(74., false, 1), (99., true, 2)] {
            files.input(
                rect,
                &Event::Press {
                    x: 90.,
                    y,
                    button: Button::Left,
                    clicks: 1,
                },
                ctrl,
            );
            assert!(files.input(rect, &Event::PointerMove { x: 110., y: y + 8. }, ctrl));
            assert!(files.tree.region().is_some());
            assert!(files.input(
                rect,
                &Event::Release {
                    x: 110.,
                    y: y + 8.,
                    button: Button::Left
                },
                ctrl
            ));
            assert!(!files.confirmed && !files.later);
            assert_eq!(files.tree.counts(0), (count, 2));
            assert_eq!(files.tree.counts(1), (count, 2));
        }
        files.tree.action("fold", Some(1));
        assert_eq!(files.tree.visible(), [0, 1]);
        files.tree.action("tick", Some(1));
        assert_eq!(files.count(), 0);
        files.tree.action("tick", Some(0));
        let mut body = json!({});
        files.write(&mut body);
        assert_eq!(body, json!({"selection":"chosen","fileIds":["a","b"]}));
    }
}

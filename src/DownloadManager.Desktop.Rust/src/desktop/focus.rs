use super::*;

fn pane(id: &str) -> Option<u8> {
    if matches!(
        id,
        "menu"
            | "add"
            | "search"
            | "palette"
            | "limit"
            | "torbox"
            | "inspector"
            | "options"
            | "server"
    ) {
        Some(0)
    } else if id.starts_with("nav:") || id.starts_with("fold:") || id == "rail.toggle" {
        Some(1)
    } else if ["row:", "package:", "provider:", "torrent-file:", "sort:"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
    {
        Some(2)
    } else if id.starts_with("inspector.") {
        Some(3)
    } else if id == "speed" || id.starts_with("graph.") {
        Some(4)
    } else {
        None
    }
}
impl Desktop {
    pub(super) fn cycle_focus(&mut self, reverse: bool, within: bool) {
        let current = pane(&self.key_focus).unwrap_or(if self.list_focus { 2 } else { 0 });
        let next = if within {
            let keys = self
                .hits
                .iter()
                .filter(|(_, id)| pane(id) == Some(current))
                .collect::<Vec<_>>();
            let Some(at) = keys.iter().position(|(_, id)| id == &self.key_focus) else {
                return;
            };
            let offset = if reverse { keys.len() - 1 } else { 1 };
            Some(&keys[(at + offset) % keys.len()].1)
        } else {
            (1..=5).find_map(|step| {
                let n = (current + if reverse { 5 - step } else { step }) % 5;
                let row = self.list.focus.as_ref().map(|id| format!("row:{id}"));
                self.hits
                    .iter()
                    .filter(|(_, id)| pane(id) == Some(n))
                    .min_by_key(|(_, id)| {
                        if n != 2 || Some(id) == row.as_ref() {
                            0
                        } else if id.starts_with("sort:") {
                            2
                        } else {
                            1
                        }
                    })
                    .map(|(_, id)| id)
            })
        };
        if let Some(id) = next {
            self.key_focus = id.clone();
            self.searching = false;
            self.file_search = false;
            self.list_focus = pane(id) == Some(2);
            self.lifecycle.header.clear();
        }
    }
    pub(super) fn focus_frame(&self, p: &mut Painter<'_>) {
        if self.key_focus.is_empty() {
            return;
        }
        if let Some((r, _)) = self.hits.iter().find(|(_, id)| *id == self.key_focus) {
            let ink = self
                .contrast
                .map(|c| c.window_text)
                .unwrap_or(if self.dark {
                    [185, 222, 255]
                } else {
                    [0, 64, 142]
                });
            let r = r.inset(1.);
            for y in [r.y, r.bottom() - 2.] {
                p.fill(Rect::new(r.x, y, r.w, 2.), ink);
            }
            for x in [r.x, r.right() - 2.] {
                p.fill(Rect::new(x, r.y, 2., r.h), ink);
            }
        }
    }
}

#[test]
fn pane_cycle_skips_hidden_inspector_and_targets_current_row() {
    let mut ui = Desktop::default();
    ui.hits = [
        "menu",
        "add",
        "nav:all",
        "sort:name",
        "row:a",
        "row:b",
        "speed",
    ]
    .map(|key| (Rect::default(), key.into()))
    .into();
    ui.list.focus = Some("b".into());
    ui.list_focus = true;
    ui.cycle_focus(false, false);
    assert_eq!(ui.key_focus, "speed");
    ui.cycle_focus(false, false);
    assert_eq!(ui.key_focus, "menu");
    ui.cycle_focus(false, true);
    assert_eq!(ui.key_focus, "add");
    ui.cycle_focus(true, false);
    ui.cycle_focus(true, false);
    assert_eq!(ui.key_focus, "row:b");
}

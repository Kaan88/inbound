use super::{Event, Provider, Rect, Value, text};
use mdshared_ui::host::Button;
use std::collections::HashSet;

// Preorder, with a subtree ending at `end` (exclusive). Selection is by file
// id within this one item. A collapsed folder keeps its children's choices.
pub(crate) struct Node {
    pub name: String,
    pub depth: usize,
    pub size: u64,
    pub end: usize,
    pub folder: bool,
    pub folded: bool,
    pub id: Option<String>,
    pub checked: bool,
    pub note: String,
}
#[derive(Default)]
pub(crate) struct Tree {
    pub nodes: Vec<Node>,
    pub selectable: usize,
    pub scroll: f32,
    drag: Option<Drag>,
    // A refresh can temporarily omit the file list or mark every file unavailable.
    // Keep the preceding choices until there are selectable files again.
    last_choices: Option<HashSet<String>>,
}
struct Drag {
    anchor: (f32, f32),
    keep: Vec<bool>,
    region: Option<Rect>,
}
impl Tree {
    pub fn visible(&self) -> Vec<usize> {
        let mut v = vec![];
        let mut i = 0;
        while let Some(n) = self.nodes.get(i) {
            v.push(i);
            i = if n.folded { n.end } else { i + 1 };
        }
        v
    }
    pub fn region(&self) -> Option<Rect> {
        self.drag.as_ref()?.region
    }
    fn drag_to(&mut self, r: Rect, x: f32, y: f32) -> bool {
        let visible = self.visible();
        let Some(d) = &mut self.drag else {
            return false;
        };
        let (ax, ay) = d.anchor;
        let top = r.y + ay - self.scroll;
        if d.region.is_none() && (top - y).abs().max((ax - x).abs()) < 4. {
            return false;
        }
        let end = y.clamp(r.y, r.bottom()) - r.y + self.scroll;
        d.region = Some(Rect::new(
            ax.min(x),
            top.min(y),
            (ax - x).abs(),
            (top - y).abs(),
        ));
        let lo = (ay.min(end) / 25.) as usize;
        let hi = (ay.max(end) / 25.) as usize;
        for (n, keep) in self.nodes.iter_mut().zip(&d.keep) {
            n.checked = *keep
        }
        for &i in visible.iter().skip(lo).take(hi - lo + 1) {
            let end = self.nodes[i].end;
            for n in &mut self.nodes[i..end] {
                n.checked = n.id.is_some()
            }
        }
        true
    }
    pub fn new(files: &[Value], previous: Option<&Self>) -> Self {
        let keep = previous.and_then(|tree| {
            if tree.selectable > 0 {
                Some(tree.chosen().into_iter().map(str::to_owned).collect())
            } else {
                tree.last_choices.clone()
            }
        });
        let mut tree = Self::default();
        let mut paths = files
            .iter()
            .map(|file| {
                let path = text(file, "relativePath")
                    .split(['\\', '/'])
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                (path, file)
            })
            .collect::<Vec<_>>();
        paths.sort_by(|a, b| a.0.cmp(&b.0));
        let mut stack: Vec<usize> = vec![];
        for (mut path, file) in paths {
            let name = path.pop();
            let size = file["size"].as_u64().unwrap_or(0);
            let shared = stack
                .iter()
                .zip(&path)
                .take_while(|(i, s)| tree.nodes[**i].name == **s)
                .count();
            stack.truncate(shared);
            for part in path.iter().skip(shared) {
                stack.push(tree.nodes.len());
                tree.nodes.push(Node {
                    name: part.to_string(),
                    depth: stack.len() - 1,
                    size: 0,
                    end: 0,
                    folder: true,
                    folded: false,
                    id: None,
                    checked: false,
                    note: String::new(),
                });
            }
            let end = tree.nodes.len() + 1;
            for &i in &stack {
                let folder = &mut tree.nodes[i];
                folder.size = folder.size.saturating_add(size);
                folder.end = end;
            }
            let key = text(file, "fileId");
            let safe = name.is_some()
                && !key.is_empty()
                && file["selectable"] == true
                && file["infected"] != true;
            tree.selectable += usize::from(safe);
            let note = if file["infected"] == true {
                "Infected"
            } else if !text(file, "note").is_empty() {
                text(file, "note")
            } else if !safe {
                "Unavailable"
            } else {
                ""
            };
            tree.nodes.push(Node {
                name: name.unwrap_or("Unsafe file path").into(),
                depth: path.len(),
                size,
                end,
                folder: false,
                folded: false,
                id: safe.then(|| key.into()),
                checked: safe && keep.as_ref().is_none_or(|ids| ids.contains(key)),
                note: note.into(),
            });
        }
        if tree.selectable == 0 {
            tree.last_choices = keep;
        }
        tree
    }
    pub fn chosen(&self) -> Vec<&str> {
        self.nodes
            .iter()
            .filter(|n| n.checked)
            .filter_map(|n| n.id.as_deref())
            .collect()
    }
    pub fn counts(&self, i: usize) -> (usize, usize) {
        self.nodes[i..self.nodes[i].end]
            .iter()
            .filter(|n| n.id.is_some())
            .fold((0, 0), |(checked, total), n| {
                (checked + usize::from(n.checked), total + 1)
            })
    }
    pub fn action(&mut self, cmd: &str, index: Option<usize>) {
        let (start, end, on) = match cmd {
            "all" | "none" => (0, self.nodes.len(), cmd == "all"),
            _ => {
                let Some(i) = index.filter(|i| *i < self.nodes.len()) else {
                    return;
                };
                if cmd == "fold" {
                    let n = &mut self.nodes[i];
                    n.folded = n.folder && !n.folded;
                    return;
                }
                let (checked, total) = self.counts(i);
                (i, self.nodes[i].end, checked != total)
            }
        };
        for n in &mut self.nodes[start..end] {
            n.checked = on && n.id.is_some()
        }
    }
}

impl Provider {
    pub(super) fn tree_input(&mut self, event: &Event, ctrl: bool) -> bool {
        let Some(r) = self.tree_rect else {
            return false;
        };
        if !self.pending.is_empty()
            || self.hosters
            || self.menu.is_some()
            || self.folder_menu
            || self.confirm.is_some()
        {
            return false;
        }
        let tree = if let Some(w) = &mut self.waiting {
            &mut w.tree
        } else {
            let page = &mut self.pages[self.tab];
            let Some(row) = page.selected.and_then(|i| page.rows.get_mut(i)) else {
                return false;
            };
            &mut row.tree
        };
        tree.input(r, event, ctrl)
    }
}

impl Tree {
    pub(crate) fn input(&mut self, r: Rect, event: &Event, ctrl: bool) -> bool {
        let tree = self;
        match *event {
            Event::Press {
                x,
                y,
                button: Button::Left,
                ..
            } if r.contains(x, y) && tree.selectable > 0 => {
                let ay = y - r.y + tree.scroll;
                if let Some(&i) = tree.visible().get((ay / 25.) as usize) {
                    let n = &tree.nodes[i];
                    let left = r.x + 12. * n.depth.min(7) as f32;
                    if n.folder && (left..left + 16.).contains(&x) {
                        return false;
                    }
                }
                tree.drag = Some(Drag {
                    anchor: (x, ay),
                    keep: tree.nodes.iter().map(|n| ctrl && n.checked).collect(),
                    region: None,
                });
            }
            Event::PointerMove { x, y } if tree.drag.is_some() => return tree.drag_to(r, x, y),
            Event::Release {
                button: Button::Left,
                ..
            } => return tree.drag.take().is_some_and(|d| d.region.is_some()),
            Event::PressLost { .. } | Event::Focus(false) | Event::Scale(_) => tree.drag = None,
            _ => {}
        }
        false
    }
}

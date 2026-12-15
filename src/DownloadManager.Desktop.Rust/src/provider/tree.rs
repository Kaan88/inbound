use super::{Value, text};
use std::collections::HashSet;

// Preorder, with a subtree ending at `end` (exclusive). Selection is by file
// id within this one item. A collapsed folder keeps its children's choices.
pub(super) struct Node {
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
pub(super) struct Tree {
    pub nodes: Vec<Node>,
    pub selectable: usize,
    pub scroll: f32,
}
impl Tree {
    pub fn new(files: &[Value], previous: Option<&Self>) -> Self {
        let keep = previous
            .filter(|t| t.selectable > 0)
            .map(|t| t.chosen().into_iter().collect::<HashSet<_>>());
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

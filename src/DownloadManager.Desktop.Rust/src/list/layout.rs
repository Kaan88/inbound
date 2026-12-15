use super::*;
use serde_json::json;

const MAX_WIDTH: f32 = 2000.;

fn column(action: &str) -> Option<Column> {
    let key = action
        .strip_prefix("list:resize:")
        .or_else(|| action.strip_prefix("sort:"))
        .unwrap_or(action);
    COLUMNS.into_iter().skip(1).find(|c| c.key == key)
}

fn minimum(key: &str) -> f32 {
    match key {
        "name" => 120.,
        "q" => 24.,
        "seeds" | "peers" | "ratio" => 36.,
        "size" | "eta" | "rate" | "up" | "uploaded" => 40.,
        "seedTime" => 50.,
        _ => 60.,
    }
}

impl List {
    pub(super) fn check_sort(&mut self) {
        if self.sort.is_some_and(|key| !self.visible(key)) {
            self.sort = None;
            self.descending = false;
        }
    }

    pub(super) fn base_width(&self, c: &Column) -> f32 {
        self.widths[self.torrents as usize]
            .get(c.key)
            .copied()
            .unwrap_or(c.width)
    }

    pub(super) fn filling_key(&self) -> &'static str {
        if self.widths[self.torrents as usize].contains_key("name") {
            COLUMNS
                .iter()
                .rev()
                .find(|c| self.visible(c.key))
                .map_or("name", |c| c.key)
        } else {
            "name"
        }
    }

    fn actual_width(&self, c: &Column) -> f32 {
        let mut width = self.base_width(c);
        if c.key == self.filling_key() {
            let total: f32 = COLUMNS
                .iter()
                .filter(|c| self.visible(c.key))
                .map(|c| self.base_width(c))
                .sum();
            width += (self.viewport.w - total - 1.).max(0.);
        }
        width
    }

    /// Incremental logical pixels. Accept a grip hit, focused sort header or bare key.
    pub fn resize_column(&mut self, action: &str, dx: f32) -> bool {
        let Some(c) = column(action).filter(|c| self.visible(c.key)) else {
            return false;
        };
        if !dx.is_finite() {
            return false;
        }
        if dx == 0. {
            return true;
        }
        let width = (self.actual_width(&c) + dx).clamp(minimum(c.key), MAX_WIDTH);
        let name = self.actual_width(&COLUMNS[1]).min(MAX_WIDTH);
        let widths = &mut self.widths[self.torrents as usize];
        widths.entry("name").or_insert(name);
        widths.insert(c.key, width);
        true
    }

    /// Double-click on a grip or keyboard reset on its focused header.
    pub fn reset_column(&mut self, action: &str) -> bool {
        let Some(c) = column(action).filter(|c| self.visible(c.key)) else {
            return false;
        };
        self.widths[self.torrents as usize].remove(c.key);
        true
    }

    /// Shift+Left/Right: -1/+1. Pass zero for reset.
    pub fn resize_key(&mut self, action: &str, direction: i32) -> bool {
        if direction == 0 {
            self.reset_column(action)
        } else {
            self.resize_column(action, direction.signum() as f32 * 10.)
        }
    }

    /// Embed in the desktop's atomic UI-state document. No job data or selection.
    pub fn layout(&self) -> Value {
        let mut expanded: Vec<_> = self.expanded.iter().collect();
        expanded.sort_unstable();
        let toggles = self.toggles.each_ref().map(|set| {
            COLUMNS
                .iter()
                .filter(|c| set.contains(c.key))
                .map(|c| c.key)
                .collect::<Vec<_>>()
        });
        json!({"version":1,"widths":self.widths,"toggles":toggles,
            "sort":self.sort,"descending":self.descending,"expanded":expanded})
    }

    /// Validate the whole document before replacing either view's preferences.
    pub fn restore_layout(&mut self, saved: &Value) -> bool {
        let Some(layout) = Self::parse_layout(saved) else {
            return false;
        };
        self.widths = layout.widths;
        self.toggles = layout.toggles;
        self.expanded = layout.expanded;
        self.sort = layout.sort;
        self.descending = layout.descending;
        self.scroll_x = 0.;
        self.end_marquee();
        true
    }

    fn parse_layout(saved: &Value) -> Option<Self> {
        let widths = saved["widths"].as_array()?;
        let toggles = saved["toggles"].as_array()?;
        if saved["version"] != 1 || widths.len() != 2 || toggles.len() != 2 {
            return None;
        }
        let known = |key: &str| COLUMNS.iter().skip(1).find(|c| c.key == key).map(|c| c.key);
        let mut layout = List::default();
        for i in 0..2 {
            for (key, width) in widths[i].as_object()? {
                let key = known(key)?;
                let width = width.as_f64()?;
                if !(minimum(key) as f64..=MAX_WIDTH as f64).contains(&width) {
                    return None;
                }
                layout.widths[i].insert(key, width as f32);
            }
            for key in toggles[i].as_array()? {
                let key = known(key.as_str()?)?;
                if key == "name" || !layout.toggles[i].insert(key) {
                    return None;
                }
            }
        }
        layout.descending = saved["descending"].as_bool()?;
        layout.sort = match saved.get("sort")? {
            Value::Null if !layout.descending => None,
            key => Some(known(key.as_str()?)?),
        };
        for id in saved["expanded"].as_array()? {
            let id = id.as_str()?;
            if id.trim().is_empty()
                || id.len() > 256
                || id.chars().any(char::is_control)
                || !layout.expanded.insert(id.to_owned())
            {
                return None;
            }
        }
        Some(layout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_freezes_actual_name_and_resets_only_current_view() {
        let mut list = List::default();
        list.viewport.w = 1400.;
        let name = list.actual_width(&COLUMNS[1]);
        assert!(name > COLUMNS[1].width);
        assert!(list.drag_thumb("list:resize:size", 20., 0.));
        assert_eq!(list.actual_width(&COLUMNS[1]), name);
        assert!(list.resize_key("sort:size", -1));
        assert_eq!(list.widths[0]["size"], 88.);
        list.resize_column("size", -999.);
        assert_eq!(list.widths[0]["size"], 40.);
        assert!(!list.resize_column("size", f32::NAN));
        list.reset_column("list:resize:size");
        assert_eq!(list.base_width(&COLUMNS[3]), 78.);
        list.resize_key("sort:name", 0);
        assert_eq!(list.filling_key(), "name");
        list.toggle_column("q");
        list.torrents = true;
        list.resize_column("seeds", 3000.);
        assert_eq!(list.widths[1]["seeds"], MAX_WIDTH);
        list.reset_columns();
        assert!(list.widths[1].is_empty());
        list.torrents = false;
        assert!(list.visible("q"));
    }

    #[test]
    fn restore_is_transactional_and_expansion_survives_jobs_first() {
        let mut list = List::default();
        list.toggle_column("lastTry");
        list.resize_column("name", 12.);
        list.torrents = true;
        list.toggle_column("ratio");
        list.resize_column("up", -5.);
        list.activate("sort:size", &[], false, false);
        list.expanded.insert("g".into());
        let saved = list.layout();
        let mut restored = List::default();
        assert!(restored.restore_layout(&saved));
        restored.reconcile(&[]);
        assert_eq!(restored.layout(), saved);
        for (path, bad) in [
            ("/version", json!(2)),
            ("/widths/0/name", json!(5)),
            ("/widths/1/up", json!(2001)),
            ("/sort", json!("icon")),
            ("/toggles/1", json!(["name"])),
            ("/toggles/0", json!(["q", "q"])),
            ("/expanded", json!([" "])),
        ] {
            let mut corrupt = saved.clone();
            corrupt["widths"][0]["name"] = json!(400);
            *corrupt.pointer_mut(path).unwrap() = bad;
            assert!(!restored.restore_layout(&corrupt));
            assert_eq!(restored.layout(), saved);
        }
    }
}

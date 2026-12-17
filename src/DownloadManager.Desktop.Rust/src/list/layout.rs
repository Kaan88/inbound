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
        let view = self.view();
        if self.sort_view != view {
            self.sorts[self.sort_view] = (self.sort, self.descending);
            (self.sort, self.descending) = self.sorts[view];
            self.sort_view = view;
            self.scroll_x = 0.;
            self.end_marquee();
        }
        if self
            .sort
            .is_some_and(|key| !self.visible(key) && !(key == "desc" && self.auto_desc()))
        {
            self.sort = None;
            self.descending = false;
        }
    }

    pub(super) fn base_width(&self, c: &Column) -> f32 {
        self.widths[self.view()]
            .get(c.key)
            .copied()
            .unwrap_or(c.width)
    }

    pub(super) fn filling_key(&self) -> Option<&'static str> {
        // An untouched Name column fills spare space. After a user resize,
        // spare space belongs to the viewport, so no grip is pinned to its edge.
        (!self.widths[self.view()].contains_key("name")).then_some("name")
    }

    pub(super) fn name_fill(&self, total: f32) -> f32 {
        (self.viewport.w - total - 1.).clamp(0., MAX_WIDTH - COLUMNS[1].width)
    }

    fn actual_width(&self, c: &Column) -> f32 {
        let mut width = self.base_width(c);
        if Some(c.key) == self.filling_key() {
            let total: f32 = COLUMNS
                .iter()
                .filter(|c| self.visible(c.key))
                .map(|c| self.base_width(c))
                .sum();
            width += self.name_fill(total);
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
        let current = self.actual_width(&c);
        let width = (current + dx).clamp(minimum(c.key), MAX_WIDTH);
        if width == current {
            return true;
        }
        let name = self.actual_width(&COLUMNS[1]);
        let view = self.view();
        let widths = &mut self.widths[view];
        widths.entry("name").or_insert(name);
        widths.insert(c.key, width);
        true
    }

    /// Double-click on a grip or keyboard reset on its focused header.
    pub fn reset_column(&mut self, action: &str) -> bool {
        let Some(c) = column(action).filter(|c| self.visible(c.key)) else {
            return false;
        };
        let view = self.view();
        self.widths[view].remove(c.key);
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
        let mut open: Vec<_> = self.inline.open.iter().collect();
        open.sort_unstable();
        let mut sorts = self.sorts;
        sorts[self.sort_view] = (self.sort, self.descending);
        let mut saved = json!({"version":2,"widths":self.widths,"toggles":toggles,
            "sorts":sorts,"expanded":expanded,"torrents":open});
        if let Some(show) = self.desc_override {
            saved["description"] = json!(show);
        }
        saved
    }

    /// Validate the whole document before replacing any view's preferences.
    pub fn restore_layout(&mut self, saved: &Value) -> bool {
        let Some(layout) = Self::parse_layout(saved) else {
            return false;
        };
        self.widths = layout.widths;
        self.toggles = layout.toggles;
        self.desc_override = layout.desc_override;
        self.expanded = layout.expanded;
        self.inline.open = layout.inline.open;
        self.inline.cache_clear();
        self.sorts = layout.sorts;
        self.sort_view = self.view();
        (self.sort, self.descending) = self.sorts[self.sort_view];
        self.scroll_x = 0.;
        self.end_marquee();
        true
    }

    fn parse_layout(saved: &Value) -> Option<Self> {
        let widths = saved["widths"].as_array()?;
        let toggles = saved["toggles"].as_array()?;
        let count = match saved["version"].as_u64()? {
            1 => 2,
            2 => 3,
            _ => return None,
        };
        if widths.len() != count || toggles.len() != count {
            return None;
        }
        let known = |key: &str| COLUMNS.iter().skip(1).find(|c| c.key == key).map(|c| c.key);
        let mut layout = List::default();
        for i in 0..count {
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
        let sort = |key: &Value, desc: &Value| {
            let descending = desc.as_bool()?;
            let key = match key {
                Value::Null if !descending => None,
                key => Some(known(key.as_str()?)?),
            };
            Some((key, descending))
        };
        if count == 2 {
            let old = sort(saved.get("sort")?, &saved["descending"])?;
            layout.sorts[..2].fill(old);
        } else {
            let sorts = saved["sorts"].as_array()?;
            if sorts.len() != count {
                return None;
            }
            for (i, pair) in sorts.iter().enumerate() {
                if pair.as_array()?.len() != 2 {
                    return None;
                }
                layout.sorts[i] = sort(&pair[0], &pair[1])?;
            }
            layout.inline.open = expansion(&saved["torrents"])?;
        }
        if let Some(desc) = saved.get("description") {
            if count == 2 || layout.toggles[0].contains("desc") {
                return None;
            }
            layout.desc_override = Some(desc.as_bool()?);
        } else if layout.toggles[0].remove("desc") {
            // Legacy layouts encoded Description in view 0 toggles:
            // v1 defaulted Description on (toggle = hide); v2 defaulted it off (toggle = show).
            layout.desc_override = Some(count != 2);
        }
        layout.expanded = expansion(&saved["expanded"])?;
        Some(layout)
    }
}

fn expansion(value: &Value) -> Option<HashSet<String>> {
    let mut ids = HashSet::new();
    for id in value.as_array()? {
        let id = id.as_str()?;
        if id.trim().is_empty()
            || id.len() > 256
            || id.chars().any(char::is_control)
            || !ids.insert(id.to_owned())
        {
            return None;
        }
    }
    Some(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_layout_and_three_independent_views_round_trip() {
        let legacy = json!({"version":1,"widths":[{},{"up":80}],"toggles":[[],[]],
            "sort":"size","descending":true,"expanded":["p"]});
        let mut list = List::default();
        assert!(list.restore_layout(&legacy));
        list.torrents = true;
        list.activate("sort:up", &[], false, false);
        list.torrents = false;
        list.provider_view = true;
        list.activate("sort:name", &[], false, false);
        list.toggle_column("lastTry");
        list.resize_column("size", 12.);
        let mut restored = List::default();
        assert!(restored.restore_layout(&list.layout()));
        assert_eq!(restored.sort, Some("size"));
        assert!(!restored.visible("lastTry"));
        restored.torrents = true;
        restored.reconcile(&[]);
        assert_eq!(restored.sort, Some("up"));
        restored.torrents = false;
        restored.provider_view = true;
        restored.reconcile(&[]);
        assert_eq!(restored.sort, Some("name"));
        assert_eq!(restored.base_width(&COLUMNS[2]), 90.);
        assert!(restored.visible("lastTry"));
    }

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
        assert_eq!(list.base_width(&COLUMNS[2]), 78.);
        list.resize_key("sort:name", 0);
        assert_eq!(list.filling_key(), Some("name"));
        list.toggle_column("q");
        list.torrents = true;
        list.resize_column("seeds", 3000.);
        assert_eq!(list.widths[1]["seeds"], MAX_WIDTH);
        list.reset_columns();
        assert!(list.widths[1].is_empty());
        list.torrents = false;
        assert!(!list.visible("q"));
    }

    #[cfg(windows)]
    #[test]
    fn boundary_grip_tracks_last_column_width_with_spare_space() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;

        let bounds = Rect::new(0., 0., 850., 120.);
        let mut gfx = Gfx::new();
        let mut bitmap = Bitmap::new(850, 120);
        let mut list = List::default();
        let mut draw_hits = |list: &mut List| {
            let mut hits = HashMap::new();
            draw(
                &mut Painter::new(&mut bitmap, &mut gfx, 1.),
                bounds,
                list,
                &[],
                true,
                &mut |rect, key| {
                    hits.insert(key.to_owned(), rect);
                },
            );
            hits
        };

        let hits = draw_hits(&mut list);
        let name = hits["list:resize:name"];
        assert_eq!(name.w, 2. * GRIP_HALF_WIDTH);
        assert_eq!(hits["sort:name"].right(), name.x);
        assert_eq!(hits["sort:size"].x, name.right());
        let edge = hits["sort:q"].right() + GRIP_HALF_WIDTH;
        assert!(hits["list:resize:q"].contains(edge, HEADER / 2.));
        assert!(hits["list:resize:q"].right() <= bounds.right());

        assert!(list.drag_thumb("list:resize:q", -40., 0.));
        let hits = draw_hits(&mut list);
        assert_eq!(hits["list:resize:q"].cx(), edge - 40.);
        assert!(list.drag_thumb("list:resize:q", -10., 0.));
        let hits = draw_hits(&mut list);
        assert_eq!(hits["list:resize:q"].cx(), edge - 50.);
        assert_eq!(hits["list:resize:name"], name);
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
            ("/version", json!(3)),
            ("/widths/0/name", json!(5)),
            ("/widths/1/up", json!(2001)),
            ("/sorts/1/0", json!("icon")),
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

    #[test]
    fn description_default_tracks_width_and_preserves_overrides_and_legacy_layouts() {
        let mut list = List::default();
        assert!(!list.visible("desc"));
        list.viewport.w = 892.8;
        assert!(!list.visible("desc"));
        list.viewport.w = 1022.;
        assert!(list.visible("desc"));
        assert!(list.activate("sort:desc", &[], false, false));
        assert_eq!((list.sort, list.descending), (Some("desc"), false));

        // Sort on auto-managed Description survives pre-draw restore and narrow widths.
        let saved_auto = list.layout();
        assert!(saved_auto.get("description").is_none());
        let mut reopened = List::default();
        assert!(reopened.restore_layout(&saved_auto));
        reopened.reconcile(&[]);
        assert_eq!(reopened.sort, Some("desc"));
        reopened.viewport.w = 892.8;
        reopened.reconcile(&[]);
        assert!(!reopened.visible("desc"));
        assert_eq!(reopened.sort, Some("desc"));
        reopened.viewport.w = 1022.;
        assert!(reopened.visible("desc"));

        // Explicitly hiding Description at a wide viewport persists and clears Description sort.
        reopened.toggle_column("desc");
        assert!(!reopened.visible("desc"));
        assert_eq!(reopened.sort, None);
        let saved_hidden = reopened.layout();
        assert_eq!(saved_hidden["description"], json!(false));
        let mut hidden = List::default();
        assert!(hidden.restore_layout(&saved_hidden));
        hidden.viewport.w = 1400.;
        assert!(!hidden.visible("desc"));
        hidden.viewport.w = 892.8;
        assert!(!hidden.visible("desc"));

        // Explicitly showing Description at a narrow viewport persists at narrow and wide widths.
        let mut narrow = List::default();
        narrow.viewport.w = 892.8;
        narrow.toggle_column("desc");
        assert!(narrow.visible("desc"));
        let saved_shown = narrow.layout();
        assert_eq!(saved_shown["description"], json!(true));
        let mut shown = List::default();
        assert!(shown.restore_layout(&saved_shown));
        shown.viewport.w = 892.8;
        assert!(shown.visible("desc"));
        shown.viewport.w = 1400.;
        assert!(shown.visible("desc"));

        // Reset restores responsive behavior in view 0 only.
        shown.torrents = true;
        shown.reset_columns();
        shown.torrents = false;
        shown.viewport.w = 892.8;
        assert!(shown.visible("desc"));
        shown.reset_columns();
        assert!(!shown.visible("desc"));
        shown.viewport.w = 1022.;
        assert!(shown.visible("desc"));

        // Legacy v1 toggle hid Description; legacy v2 toggle showed Description.
        let legacy_v1 = json!({"version":1,"widths":[{},{}],"toggles":[["desc"],[]],
            "sort":null,"descending":false,"expanded":[]});
        let mut from_v1 = List::default();
        assert!(from_v1.restore_layout(&legacy_v1));
        from_v1.viewport.w = 1400.;
        assert!(!from_v1.visible("desc"));

        let legacy_v2 = json!({"version":2,"widths":[{},{},{}],"toggles":[["desc"],[],[]],
            "sorts":[[null,false],[null,false],[null,false]],"expanded":[],"torrents":[]});
        let mut from_v2 = List::default();
        assert!(from_v2.restore_layout(&legacy_v2));
        from_v2.viewport.w = 892.8;
        assert!(from_v2.visible("desc"));

        // Corrupt description fields are rejected transactionally.
        for bad in [
            json!({"version":2,"widths":[{},{},{}],"toggles":[[],[],[]],
                "sorts":[[null,false],[null,false],[null,false]],"expanded":[],"torrents":[],
                "description":"yes"}),
            json!({"version":2,"widths":[{},{},{}],"toggles":[["desc"],[],[]],
                "sorts":[[null,false],[null,false],[null,false]],"expanded":[],"torrents":[],
                "description":false}),
            json!({"version":1,"widths":[{},{}],"toggles":[[],[]],
                "sort":null,"descending":false,"expanded":[],"description":true}),
        ] {
            let before = from_v2.layout();
            assert!(!from_v2.restore_layout(&bad));
            assert_eq!(from_v2.layout(), before);
        }
    }
}

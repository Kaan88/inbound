use super::*;

pub(super) struct Marquee {
    origin: (f32, f32),
    start_content: (f32, f32),
    pointer: (f32, f32),
    active: bool,
    jobs: HashSet<String>,
    groups: HashSet<String>,
    projected: bool,
    files: HashSet<String>,
}

impl List {
    /// Capture a blank press or a row drag past the movement threshold. All coordinates are window DIPs.
    pub fn begin_marquee(&mut self, x: f32, y: f32, ctrl: bool) -> bool {
        let v = self.viewport;
        if !(x >= v.x && x < v.right() && y >= v.y && y < v.bottom()) {
            return false;
        }
        if !ctrl {
            self.clear();
        }
        self.marquee = Some(Marquee {
            origin: (x, y),
            start_content: (x - v.x + self.scroll_x, y - v.y + self.scroll_y),
            pointer: (x, y),
            active: false,
            jobs: self.selected.clone(),
            groups: self.selected_groups.clone(),
            projected: self.inline.projected,
            files: self
                .highlighted_files
                .iter()
                .chain(self.inline.focus.iter())
                .cloned()
                .collect(),
        });
        true
    }

    /// Forward captured moves, including moves beyond the bounds and after wheel scroll.
    pub fn update_marquee(&mut self, x: f32, y: f32, jobs: &[Value]) -> bool {
        let Some(mut drag) = self.marquee.take() else {
            return false;
        };
        drag.pointer = (x, y);
        drag.active |= (x - drag.origin.0).hypot(y - drag.origin.1) >= 6.;
        if drag.active {
            let v = self.viewport;
            let start = drag.start_content.1;
            let end = (y - v.y).clamp(0., v.h) + self.scroll_y;
            let prefix = self.provider_height(self.provider_rows().count(), !jobs.is_empty());
            let order = self.order(jobs, now());
            let rows = self.visible_rows(
                start.min(end) - prefix,
                (end - start).abs(),
                order.len(jobs),
            );
            self.selected.clone_from(&drag.jobs);
            self.selected_groups.clone_from(&drag.groups);
            self.inline.projected = drag.projected;
            self.highlighted_files.clone_from(&drag.files);
            self.focus = None;
            self.inline.focus = None;
            self.group_focus = None;
            self.anchor = None;
            if !rows.is_empty() {
                let (first, last) = if end >= start {
                    (rows.start, rows.end - 1)
                } else {
                    (rows.end - 1, rows.start)
                };
                let i = order.owner(first, jobs);
                self.anchor = Some(order.package(i, jobs).map_or_else(
                    || text(&jobs[i], "id").to_owned(),
                    |p| format!("package:{}", p.id()),
                ));
                let target = order.owner(last, jobs);
                self.group_focus = order.package(target, jobs).map(|p| p.id().to_owned());
                self.focus = jobs.get(target).map(|j| text(j, "id").to_owned());
                self.select_range(first, last, jobs, &order, false);
                if self.inline.projected {
                    self.inline.focus = order.file(last, jobs).map(|f| f.key.clone());
                    self.anchor = order.file(first, jobs).map(|f| f.key.clone());
                    for i in rows {
                        if let Some(f) = order.file(i, jobs) {
                            self.highlighted_files.insert(f.key.clone());
                        }
                    }
                } else {
                    self.highlighted_files.clear();
                }
                if self
                    .focus
                    .as_ref()
                    .is_some_and(|id| !self.selected.contains(id))
                {
                    self.focus = None;
                }
            } else {
                self.update_package();
            }
        }
        self.marquee = Some(drag);
        true
    }

    /// Call every 30 ms while captured. True means scroll and selection changed.
    pub fn tick_marquee(&mut self, jobs: &[Value]) -> bool {
        let Some(drag) = self.marquee.as_ref().filter(|d| d.active) else {
            return false;
        };
        let (x, y) = drag.pointer;
        let v = self.viewport;
        let edge = 28_f32.min(v.h / 2.);
        let offset = y - v.y;
        let depth = offset - offset.clamp(edge, v.h - edge);
        if depth == 0. {
            return false;
        }
        let before = self.scroll_y;
        self.scroll(0., depth.signum() * (2. + depth.abs() / 3.).min(40.));
        self.scroll_y != before && self.update_marquee(x, y, jobs)
    }

    /// Release capture on pointer up, focus loss or view change.
    pub fn end_marquee(&mut self) -> bool {
        self.marquee.take().is_some()
    }

    pub(super) fn reconcile_marquee(&mut self, jobs: &[Value]) {
        if let Some(drag) = &mut self.marquee {
            // A live snapshot must not let a Ctrl drag resurrect retired IDs.
            drag.jobs.retain(|id| self.selected.contains(id));
            drag.groups.retain(|id| self.selected_groups.contains(id));
            let (x, y) = drag.pointer;
            self.update_marquee(x, y, jobs);
        }
    }

    pub(super) fn marquee_rect(&self) -> Option<Rect> {
        let drag = self.marquee.as_ref().filter(|d| d.active)?;
        let v = self.viewport;
        let x = v.x + drag.start_content.0 - self.scroll_x;
        let y = v.y + drag.start_content.1 - self.scroll_y;
        let (px, py) = drag.pointer;
        let left = x.min(px).max(v.x);
        let top = y.min(py).max(v.y);
        let w = x.max(px).min(v.right()) - left;
        let h = y.max(py).min(v.bottom()) - top;
        (w > 0. && h > 0.).then(|| Rect::new(left, top, w, h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ctrl_drag_retracts_across_scroll_and_drops_retired_ids() {
        let jobs: Vec<_> = (0..10).map(|i| json!({"id":i.to_string()})).collect();
        let mut list = List {
            viewport: Rect::new(50., 100., 200., 3. * ROW),
            max_y: 7. * ROW,
            scroll_y: ROW,
            ..Default::default()
        };
        list.activate("row:9", &jobs, false, false);
        assert!(!list.begin_marquee(249., 99., true));
        assert!(list.begin_marquee(249., 101., true));
        list.update_marquee(247., 103., &jobs);
        assert!(list.marquee_rect().is_none());
        list.update_marquee(80., 300., &jobs);
        assert_eq!(list.selected.len(), 4);
        assert!(list.tick_marquee(&jobs));
        assert_eq!(list.scroll_y, ROW + 40.);
        assert_eq!(list.marquee_rect().unwrap().y, 100.);
        assert!(list.selected.contains("1") && list.selected.contains("5"));
        list.update_marquee(80., 101., &jobs);
        assert_eq!(
            list.selected,
            HashSet::from(["1".into(), "2".into(), "9".into()])
        );
        list.reconcile(&jobs[..9]);
        assert!(!list.selected.contains("9"));
        assert!(list.end_marquee());
        assert!(!list.tick_marquee(&jobs));
    }

    #[test]
    fn child_drag_highlights_the_files_but_targets_only_the_owner() {
        let mut list = List {
            viewport: Rect::new(0., 0., 500., 300.),
            ..Default::default()
        };
        let jobs =
            [json!({"id":"t","state":"downloading","torrent":{"hasMetadata":true,"fileCount":2}})];
        assert!(list.activate("torrent-expand:t", &jobs, false, false));
        assert_eq!(list.torrent_reads(&jobs), ["t"]);
        list.track_torrent_read("t", Some("r".into()));
        assert!(list.torrent_reply(
            "r",
            &json!({"ok":true,"files":[{"index":0,"path":"a"},{"index":1,"path":"b"}]})
        ));
        list.begin_marquee(100., ROW + 5., false);
        list.update_marquee(240., 2. * ROW + 8., &jobs);
        list.end_marquee();
        assert_eq!(
            list.highlighted_files,
            HashSet::from(["torrent-file:t:0".into(), "torrent-file:t:1".into()])
        );
        assert_eq!(list.inline.focus.as_deref(), Some("torrent-file:t:1"));
        assert_eq!(list.selected, HashSet::from(["t".into()]));
    }

    #[test]
    fn compact_drag_selects_only_the_second_local_row_after_provider() {
        let mut list = List {
            dense: true,
            viewport: Rect::new(0., 0., 300., 200.),
            provider: vec![json!({"provider":"torbox","id":"side"})],
            ..Default::default()
        };
        let jobs = [json!({"id":"a"}), json!({"id":"b"}), json!({"id":"c"})];
        // Provider + divider + first local row = 31 + 4 + 31.
        assert!(list.begin_marquee(299., 66., false));
        list.update_marquee(20., 97., &jobs);
        assert_eq!(list.selected, HashSet::from(["b".into()]));
    }

    #[test]
    fn upward_drag_uses_sorted_packages_and_skips_provider_prefix() {
        let mut list = List {
            viewport: Rect::new(0., 0., 300., 200.),
            groups: vec![json!({"id":"g","name":"Zoo","jobIds":["a","b"]})],
            provider: vec![json!({"provider":"torbox","id":"side"})],
            ..Default::default()
        };
        let jobs = [
            json!({"id":"a"}),
            json!({"id":"b"}),
            json!({"id":"c","fileName":"Alpha"}),
        ];
        list.activate("sort:name", &jobs, false, false);
        list.begin_marquee(90., 150., false);
        list.update_marquee(20., 2. * ROW + 4., &jobs);
        assert_eq!(list.package.as_deref(), Some("g"));
        assert_eq!(list.selected.len(), 2);
        list.update_marquee(20., 0., &jobs);
        assert_eq!(list.selected.len(), 3);
        assert!(!list.selected.contains("side"));
        assert_eq!(list.focus.as_deref(), Some("c"));
        list.end_marquee();
        list.begin_marquee(90., 150., false);
        list.end_marquee();
        assert!(list.selected.is_empty());
    }
}

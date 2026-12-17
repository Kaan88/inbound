//! Pane clicks and internal copy drags use the painted row order, not raw
//! indices into an unfiltered listing. A drag never sends a transfer itself.
use super::*;
use mdshared_ui::host::Button;

#[derive(Default)]
pub(super) struct Gestures {
    left: bool,
    list_focus: bool,
    anchors: [Option<Anchor>; 2],
    drawn: Option<[Grid; 2]>,
    press: Option<Press>,
}

#[derive(Clone, PartialEq)]
struct Listing {
    endpoint: Value,
    path: String,
    token: String,
    ready: bool,
    loaded: usize,
    sort: String,
    desc: bool,
}

struct Anchor {
    listing: Listing,
    index: usize,
    entry: Value,
}

#[derive(PartialEq)]
struct Grid {
    listing: Listing,
    order: Vec<usize>,
    scroll: usize,
    painted: Vec<Value>,
}

struct Press {
    grids: [Grid; 2],
    left: bool,
    index: usize,
    selection: Vec<(usize, Value)>,
    at: (f32, f32),
    check: bool,
    ctrl: bool,
    shift: bool,
    dragged: bool,
}

fn in_list(b: Rect, x: f32, y: f32) -> bool {
    b.contains(x, y) && y >= b.y + 113. && y < b.bottom() - 32.
}

impl Grid {
    fn hit(&self, b: Rect, x: f32, y: f32) -> Option<usize> {
        if !in_list(b, x, y) || x < b.x + 3. || x >= b.right() - 3. {
            return None;
        }
        let dy = y - b.y - 113.;
        let row = (dy / 31.) as usize;
        if dy % 31. >= 28. || row >= self.painted.len() {
            return None;
        }
        self.order.get(self.scroll + row).copied()
    }
}

impl Sites {
    pub(super) fn grid_pressed(&self) -> bool {
        self.gestures.press.is_some()
    }

    pub(super) fn left_focused(&self) -> bool {
        self.two && self.gestures.left
    }

    pub(super) fn focus_grid(&mut self, left: bool) {
        self.gestures.left = left;
        self.gestures.list_focus = true;
    }

    pub(super) fn reset_grid_focus(&mut self) {
        self.gestures.left = false;
        self.gestures.list_focus = false;
        self.gestures.press = None;
    }

    fn grid_pane(&self, left: bool) -> &Pane {
        if left { &self.local } else { &self.remote }
    }

    fn grids(&self, rows: &compare::Comparison) -> [Grid; 2] {
        [false, true].map(|left| {
            let pane = self.grid_pane(left);
            let visible = if left { &rows.local } else { &rows.remote };
            let b = self.grid_region(left);
            let count = ((b.h - 145.) / 31.).floor().max(1.) as usize;
            Grid {
                listing: Listing {
                    endpoint: identity(if left { &self.second.site } else { &self.site }),
                    path: pane.path.clone(),
                    token: pane.listing.clone(),
                    ready: pane.ready && (!left || self.two),
                    loaded: pane.items.len(),
                    sort: pane.sort.clone(),
                    desc: pane.desc,
                },
                order: visible.iter().map(|&(i, _)| i).collect(),
                scroll: pane.scroll,
                painted: visible
                    .iter()
                    .skip(pane.scroll)
                    .take(count)
                    .map(|&(i, _)| pane.items[i].clone())
                    .collect(),
            }
        })
    }

    pub(super) fn draw_gesture_rows(&mut self, rows: &compare::Comparison) {
        self.gestures.drawn = Some(self.grids(rows));
    }

    fn current_grids(&mut self) -> Option<[Grid; 2]> {
        if !self.visible
            || !self.enabled()
            || self.id().is_empty()
            || self.modal()
            || self.pending.is_some()
            || !self.queue.is_empty()
        {
            return None;
        }
        let rows = self.navigation_rows();
        let grids = self.grids(&rows);
        (self.gestures.drawn.as_ref() == Some(&grids)).then_some(grids)
    }

    fn grid_press(&mut self, x: f32, y: f32, ctrl: bool, shift: bool) -> bool {
        self.gestures.press = None;
        let left = self.two && in_list(self.grid_region(true), x, y);
        if !left && !in_list(self.grid_region(false), x, y) {
            return false;
        }
        if self.modal() || self.id().is_empty() {
            return false;
        }
        let Some(grids) = self.current_grids() else {
            return true;
        };
        self.focus_grid(left);
        #[cfg(windows)]
        {
            self.recycle.list_focus =
                left && !self.has_second() && self.local_allowed() && self.local.ready;
        }
        let grid = &grids[left as usize];
        let b = self.grid_region(left);
        let Some(index) = grid.hit(b, x, y) else {
            return false;
        };
        let pane = self.grid_pane(left);
        if !grid.listing.ready || !leaf(name(&pane.items[index])) {
            return true;
        }
        let selection = pane
            .picked
            .iter()
            .map(|&i| (i, pane.items[i].clone()))
            .collect();
        self.gestures.press = Some(Press {
            grids,
            left,
            index,
            selection,
            at: (x, y),
            check: x < b.x + 28.,
            ctrl,
            shift,
            dragged: false,
        });
        true
    }

    fn grid_release(&mut self, press: Press, x: f32, y: f32) {
        let left = press.left;
        let i = press.index;
        if self.current_grids().as_ref() != Some(&press.grids) {
            return;
        }
        let pane = self.grid_pane(left);
        if pane.picked.len() != press.selection.len()
            || press
                .selection
                .iter()
                .any(|(j, v)| !pane.picked.contains(j) || pane.items.get(*j) != Some(v))
        {
            return;
        }
        let grid = &press.grids[left as usize];
        let dest = self.grid_region(!left);
        if self.two && in_list(dest, x, y) {
            if !press.ctrl && !press.shift {
                self.grid_drop(left, i, grid);
            }
            return;
        }
        let b = self.grid_region(left);
        if press.dragged || grid.hit(b, x, y) != Some(i) {
            return;
        }
        if folder(&pane.items[i]) && !press.check && !press.ctrl && !press.shift {
            let op = if !left {
                "dir"
            } else if self.has_second() {
                "leftDir"
            } else {
                "ldir"
            };
            self.pane_action(&format!("{op}:{i}"));
            return;
        }
        self.grid_pick(
            left,
            grid,
            i,
            press.ctrl || press.check && !press.shift,
            press.shift,
        );
    }

    fn grid_pick(&mut self, left: bool, grid: &Grid, i: usize, additive: bool, shift: bool) {
        let pane = if left {
            &mut self.local
        } else {
            &mut self.remote
        };
        let anchor = &mut self.gestures.anchors[left as usize];
        if shift
            && let Some(a) = anchor.as_ref()
            && a.listing == grid.listing
            && pane.picked.contains(&a.index)
            && pane.items.get(a.index) == Some(&a.entry)
            && let Some(start) = grid.order.iter().position(|&j| j == a.index)
            && let Some(end) = grid.order.iter().position(|&j| j == i)
        {
            if !additive {
                pane.picked.clear();
            }
            for &j in &grid.order[start.min(end)..=start.max(end)] {
                if leaf(name(&pane.items[j])) {
                    pane.picked.insert(j);
                }
            }
            return;
        }
        if !additive {
            pane.picked.clear();
        }
        if !pane.picked.remove(&i) {
            pane.picked.insert(i);
        }
        *anchor = Some(Anchor {
            listing: grid.listing.clone(),
            index: i,
            entry: pane.items[i].clone(),
        });
    }

    fn grid_drop(&mut self, left: bool, i: usize, grid: &Grid) {
        if !self.local.ready
            || !self.remote.ready
            || self.local.path.is_empty()
            || !self.remote.path.starts_with('/')
            || self.hello["readOnly"] == true
            || left && self.site["readOnly"] == true
            || self.has_second()
                && (self.remote_side(true).is_none()
                    || !left && self.second.site["readOnly"] == true)
            || !self.has_second() && !self.local_allowed() && !has(&self.hello, "folders")
        {
            return;
        }
        if !self.grid_pane(left).picked.contains(&i) {
            self.grid_pick(left, grid, i, false, false);
        }
        if self.has_second() {
            self.prepare_between(left);
        } else {
            self.prepare_transfer(if left { "upload" } else { "download" });
        }
    }

    pub(super) fn pane_event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if self.modal()
            || matches!(
                event,
                Event::Press { .. } | Event::PressLost { .. } | Event::Focus(false)
            )
            || matches!(event, Event::Key(k) if k.name == Some(KeyName::Tab))
        {
            self.gestures.list_focus = false;
        }
        if self.navigation_event(cx, event) {
            if matches!(event, Event::Key(_) | Event::Text(_)) {
                self.gestures.list_focus = false;
            }
            if matches!(
                event,
                Event::Press { .. }
                    | Event::Release { .. }
                    | Event::Focus(false)
                    | Event::PressLost { .. }
            ) {
                self.gestures.press = None;
            }
            return true;
        }
        if let Some(id) = self.copy_shortcut(event) {
            self.address_action(id);
            return true;
        }
        let mods = cx.mods();
        self.gesture_event(event, mods.ctrl, mods.shift)
    }

    fn copy_shortcut(&self, event: &Event) -> Option<&'static str> {
        let Event::Key(key) = event else { return None };
        if !self.gestures.list_focus
            || self.caret.is_some()
            || !self.fields.is_empty()
            || key.repeat
            || !key.mods.ctrl
            || !key.mods.shift
            || key.mods.alt
            || key.name != Some(KeyName::Char('c'))
        {
            return None;
        }
        let id = if self.gestures.left {
            "localCopyPath"
        } else {
            "copyAddress"
        };
        self.can_address_action(id).then_some(id)
    }

    fn gesture_event(&mut self, event: &Event, ctrl: bool, shift: bool) -> bool {
        match *event {
            Event::Press {
                button: Button::Left,
                x,
                y,
                ..
            } => self.grid_press(x, y, ctrl, shift),
            Event::PointerMove { x, y } if self.gestures.press.is_some() => {
                let p = self.gestures.press.as_mut().unwrap();
                p.dragged |= (p.at.0 - x).abs().max((p.at.1 - y).abs()) >= 5.;
                self.pointer = (x, y);
                true
            }
            Event::Release {
                button: Button::Left,
                x,
                y,
            } => {
                let Some(press) = self.gestures.press.take() else {
                    return false;
                };
                self.grid_release(press, x, y);
                true
            }
            Event::Key(ref key) if key.name == Some(KeyName::Escape) => {
                self.gestures.press.take().is_some()
            }
            Event::Focus(false)
            | Event::PressLost { .. }
            | Event::Press { .. }
            | Event::Wheel { .. } => {
                self.gestures.press = None;
                false
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_shortcut_needs_a_focused_live_list_and_never_falls_back() {
        let mut s = setup(false);
        s.site["kind"] = json!("sftp");
        let mut key = mdshared_ui::host::KeyPress {
            name: Some(KeyName::Char('c')),
            mods: Default::default(),
            text: None,
            repeat: false,
        };
        key.mods.ctrl = true;
        key.mods.shift = true;
        let event = Event::Key(key);
        assert_eq!(s.copy_shortcut(&event), None);
        s.focus_grid(false);
        assert_eq!(s.copy_shortcut(&event), Some("copyAddress"));
        s.focus_grid(true);
        assert_eq!(s.copy_shortcut(&event), None); // managed Host folder
        s.hello = json!({"hostKind":"windows","capabilities":["sites","folderPicker"]});
        s.local.path = if cfg!(windows) { r"C:\Files" } else { "/Files" }.into();
        assert_eq!(s.copy_shortcut(&event), Some("localCopyPath"));
        let mut replaced = setup(true);
        replaced.site["kind"] = json!("sftp");
        replaced.focus_grid(true);
        replaced.update_second(&[]);
        assert!(!replaced.has_second());
        assert!(replaced.can_address_action("copyAddress"));
        assert_eq!(replaced.copy_shortcut(&event), None);
        s.two = false;
        assert_eq!(s.copy_shortcut(&event), None);
        s.focus_grid(false);
        s.dialog = Dialog::Info;
        assert_eq!(s.copy_shortcut(&event), None);
        s.dialog = Dialog::None;
        s.pending = Some(("sites.browse".into(), Value::Null));
        assert_eq!(s.copy_shortcut(&event), None);
        s.pending = None;
        let Event::Key(mut key) = event else {
            unreachable!()
        };
        key.mods.shift = false;
        assert_eq!(s.copy_shortcut(&Event::Key(key)), None);
    }

    fn setup(second: bool) -> Sites {
        let mut s = Sites {
            visible: true,
            two: true,
            hello: json!({"capabilities":["sites","folders","sitesRemoteCopy"],"managed":true}),
            site: json!({"id":"r","host":"right"}),
            ..Default::default()
        };
        s.sites.push(s.site.clone());
        if second {
            s.second.site = json!({"id":"l","host":"left"});
            s.sites.push(s.second.site.clone());
        }
        for (pane, path) in [(&mut s.local, "/left"), (&mut s.remote, "/right")] {
            pane.ready = true;
            pane.path = path.into();
            pane.listing = path.into();
            pane.items = ["a", "b", "c", "d"]
                .map(|n| json!({"name":n,"isFolder":false,"size":1}))
                .into();
            pane.total = pane.items.len();
        }
        s.regions[1] = Rect::new(0., 0., 300., 400.);
        s.regions[2] = Rect::new(370., 0., 300., 400.);
        let rows = s.navigation_rows();
        s.draw_gesture_rows(&rows);
        s
    }

    fn press(s: &mut Sites, x: f32, row: usize, ctrl: bool, shift: bool) {
        assert!(s.gesture_event(
            &Event::Press {
                button: Button::Left,
                x,
                y: 120. + row as f32 * 31.,
                clicks: 1,
            },
            ctrl,
            shift
        ));
    }

    fn release(s: &mut Sites, x: f32, row: usize) {
        assert!(s.gesture_event(
            &Event::Release {
                button: Button::Left,
                x,
                y: 120. + row as f32 * 31.,
            },
            false,
            false
        ));
    }

    #[test]
    fn painted_scroll_lanes_page_drag_and_cancel_independently() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        let mut bitmap = Bitmap::new(1404, 820);
        let mut gfx = Gfx::new();
        let mut draw = |s: &mut Sites| {
            s.draw(
                &mut Painter::new(&mut bitmap, &mut gfx, 1.),
                Rect::new(0., 0., 1404., 820.),
                true,
                &mut |_, _| {},
            )
        };
        let mut s = setup(true);
        for pane in [&mut s.local, &mut s.remote] {
            pane.items = (0..100)
                .map(|i| json!({"name":format!("file{i}")}))
                .collect();
            pane.total = pane.items.len();
        }
        s.expanded = true;
        s.transfers = (0..100)
            .map(|i| json!({"id":i.to_string(),"state":"running"}))
            .collect();
        let down = |x, y| Event::Press {
            x,
            y,
            button: Button::Left,
            clicks: 1,
        };
        let up = |x, y| Event::Release {
            x,
            y,
            button: Button::Left,
        };
        for i in [1, 2, 3, 0] {
            if i == 0 {
                s.site = Value::Null;
                s.sites = (0..100)
                    .map(|j| json!({"id":j.to_string(),"name":"NAS"}))
                    .collect();
            }
            draw(&mut s);
            let b = s.regions[i];
            let (top, bottom) = match i {
                0 => (b.y + 29., b.bottom() - 32.),
                3 => (b.y, b.bottom()),
                _ => (s.grid_region(i == 1).y + 113., b.bottom() - 32.),
            };
            let x = b.right() - 12.;
            assert!(!s.scroll_event(&down(x - 10., top + 3.)));
            assert!(s.scroll_event(&down(x, bottom - 3.)));
            assert!(s.scroll_event(&up(20., 20.)));
            let page = *s.row_scroll(i);
            assert!((1..50).contains(&page));
            *s.row_scroll(i) = 0;
            draw(&mut s);
            assert!(s.scroll_event(&down(x, top + 3.)));
            assert!(s.scroll_event(&Event::PointerMove { x: 0., y: 900. }));
            assert_eq!(*s.row_scroll(i), 100 - page);
            draw(&mut s);
            assert!(s.scroll_event(&up(0., 0.)));
            assert_eq!(*s.row_scroll(i), 0);
            draw(&mut s);
            assert!(s.scroll_event(&down(x, top + 3.)));
            assert!(!s.scroll_event(&Event::Focus(false)));
            assert!(!s.scroll_event(&Event::PointerMove { x, y: bottom }));
            assert!(!s.scroll_event(&up(x, bottom)));
            assert_eq!(*s.row_scroll(i), 0);
            assert!(!s.grid_pressed());
        }
        let b = s.regions[0];
        assert!(s.scroll_event(&down(b.right() - 12., b.y + 32.)));
        s.sites.truncate(1);
        s.expanded = false;
        draw(&mut s);
        assert!(s.scroll_event(&up(b.cx(), b.y + 32.)));
        let b = s.regions[0];
        assert!(!s.scroll_event(&down(b.right() - 12., b.y + 32.)));
    }

    #[test]
    fn painted_pane_rows_and_pointer_targets_agree_across_layouts() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::{Gfx, Painter};
        let mut gfx = Gfx::new();
        for (width, scale, second) in [(1404., 1., true), (1404., 1.5, false), (840., 1.5, true)] {
            let mut bitmap = Bitmap::new((width * scale) as u32, (820. * scale) as u32);
            let mut s = setup(second);
            if !second {
                s.hello = json!({"hostKind":"windows","capabilities":["sites","folderPicker"]});
            }
            let mut hits = Vec::new();
            s.draw(
                &mut Painter::new(&mut bitmap, &mut gfx, scale),
                Rect::new(0., 0., width, 820.),
                true,
                &mut |r, id| hits.push((r, id.to_owned())),
            );
            for (pane, prefix) in [(1, "lpick"), (2, "pick")] {
                for index in 0..4 {
                    let target = format!("sites.{prefix}:{index}");
                    let (r, _) = hits.iter().find(|(_, id)| id == &target).expect(&target);
                    assert!(s.grid_press(r.cx(), r.cy(), false, false));
                    let press = s.gestures.press.take().expect(&target);
                    assert_eq!(
                        (press.left, press.index),
                        (pane == 1, index),
                        "{target} at {width}"
                    );
                }
            }
            for (r, _) in hits.iter().filter(|(_, id)| id == "sites.up") {
                assert!(
                    !in_list(s.grid_region(false), r.cx(), r.cy()),
                    "parent must not resolve to a file"
                );
            }
        }
    }

    #[test]
    fn ranges_use_display_order_and_keep_independent_anchors() {
        let mut s = setup(true);
        let rows = s.navigation_rows();
        let [_, mut grid] = s.grids(&rows);
        grid.order = vec![3, 0, 2];
        s.grid_pick(true, &grid, 3, false, false);
        press(&mut s, 450., 1, false, false);
        release(&mut s, 450., 1);
        s.grid_pick(true, &grid, 2, false, true);
        assert_eq!(s.local.picked, BTreeSet::from([0, 2, 3]));
        s.grid_pick(true, &grid, 0, false, true);
        assert_eq!(s.local.picked, BTreeSet::from([0, 3]));
        press(&mut s, 450., 3, false, true);
        release(&mut s, 450., 3);
        assert_eq!(s.remote.picked, BTreeSet::from([1, 2, 3]));
        press(&mut s, 450., 2, true, false);
        release(&mut s, 450., 2);
        assert_eq!(s.remote.picked, BTreeSet::from([1, 3]));
    }

    #[test]
    fn drop_reviews_the_selected_group_without_starting_a_transfer() {
        for (second, from, to, direction, source) in [
            (false, 70., 450., "upload", "r"),
            (false, 450., 70., "download", "r"),
            (true, 70., 450., "between", "l"),
            (true, 450., 70., "between", "r"),
        ] {
            let mut s = setup(second);
            press(&mut s, from, 0, false, false);
            release(&mut s, from, 0);
            press(&mut s, from, 2, true, false);
            release(&mut s, from, 2);
            press(&mut s, from, 0, false, false);
            s.gesture_event(&Event::PointerMove { x: to, y: 260. }, false, false);
            release(&mut s, to, 5);
            let c = s.conflict.as_ref().unwrap();
            assert_eq!(c.request["siteId"], source);
            assert_eq!(c.request["direction"], direction);
            assert_eq!(c.pairs.len(), 2);
            assert_eq!(c.request["names"][1]["name"], "c");
            assert!(s.queue.is_empty() && s.pending.is_none());
        }
    }

    #[test]
    fn stale_or_read_only_drop_never_retargets() {
        for change in 0..6 {
            let mut s = setup(true);
            press(&mut s, 450., 0, false, false);
            match change {
                0 => s.second.site["authorizationRevision"] = json!("changed"),
                1 => s.local.listing.clear(),
                2 => s.remote.items[0]["size"] = json!(2),
                3 => s.second.site["readOnly"] = json!(true),
                4 => s.local.path = "/elsewhere".into(),
                _ => s.two = false,
            }
            let rows = s.navigation_rows();
            s.draw_gesture_rows(&rows);
            release(&mut s, 70., 5);
            assert!(!s.modal() && s.queue.is_empty() && s.remote.picked.is_empty());
        }
    }
}

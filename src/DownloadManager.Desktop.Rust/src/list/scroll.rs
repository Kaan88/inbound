use super::{List, Painter, Rect, TRACK};

const ACROSS: [&str; 3] = ["list:left", "list:thumb-x", "list:right"];
const DOWN: [&str; 3] = ["list:up", "list:thumb-y", "list:down"];

#[derive(Default)]
pub(super) struct Widths {
    across: Option<f32>,
    down: Option<f32>,
}

fn thumb_length(length: f32, max: f32) -> f32 {
    (length * length / (length + max)).max(24.).min(length)
}

impl List {
    /// Derive paint state from the shell's hits. Capture stays with the shell.
    pub fn scrollbar_state(&mut self, hover: &str, pressed: Option<&str>) {
        let width = |ids: [&str; 3]| {
            if pressed.is_some_and(|id| ids.contains(&id)) {
                Some(10.)
            } else if pressed.is_none() && ids.contains(&hover) {
                Some(8.)
            } else {
                None
            }
        };
        self.scrollbar_widths = Widths {
            across: width(ACROSS),
            down: width(DOWN),
        };
    }

    /// Pass the captured thumb hit and incremental pointer movement in logical pixels.
    pub fn drag_thumb(&mut self, action: &str, dx: f32, dy: f32) -> bool {
        let scale = |len, max| {
            let travel = len - thumb_length(len, max);
            if travel > 0. { max / travel } else { 0. }
        };
        match action {
            "list:thumb-x" => self.scroll(dx * scale(self.viewport.w, self.max_x), 0.),
            "list:thumb-y" => self.scroll(0., dy * scale(self.viewport.h, self.max_y)),
            _ if action.starts_with("list:resize:") => return self.resize_column(action, dx),
            _ => return false,
        }
        true
    }

    pub(super) fn draw_scrollbars(
        &self,
        p: &mut Painter<'_>,
        muted: [u8; 3],
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        let view = self.viewport;
        for horizontal in [false, true] {
            let (length, max, pos, width, ids) = if horizontal {
                (
                    view.w,
                    self.max_x,
                    self.scroll_x,
                    self.scrollbar_widths.across,
                    ACROSS,
                )
            } else {
                (
                    view.h,
                    self.max_y,
                    self.scroll_y,
                    self.scrollbar_widths.down,
                    DOWN,
                )
            };
            if max <= 0. {
                continue;
            }
            let rect = |start, len| {
                if horizontal {
                    Rect::new(view.x + start, view.bottom(), len, TRACK)
                } else {
                    Rect::new(view.right(), view.y + start, TRACK, len)
                }
            };
            let thumb = thumb_length(length, max);
            let start = (length - thumb) * pos / max;
            if start > 0. {
                hit(rect(0., start), ids[0]);
            }
            if start + thumb < length {
                hit(rect(start + thumb, length - start - thumb), ids[2]);
            }
            hit(rect(start, thumb), ids[1]);
            if width.is_some() {
                p.fill_a(rect(0., length), muted, 0.10);
            }
            let w = width.unwrap_or(4.);
            let inset = (TRACK - w) / 2.;
            let mut ink = rect(start, thumb);
            if horizontal {
                ink.y += inset;
                ink.h = w;
            } else {
                ink.x += inset;
                ink.w = w;
            }
            p.rbox_a(ink, w / 2., muted, 0.75);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_axis_stays_wide_off_track_until_release() {
        let mut list = List::default();
        list.scrollbar_state("list:right", None);
        let hover = list.scrollbar_widths.across.unwrap();
        list.scrollbar_state("list:down", Some("list:thumb-x"));
        assert!(list.scrollbar_widths.across.unwrap() > hover);
        assert!(list.scrollbar_widths.down.is_none());
        list.scrollbar_state("list:down", None);
        assert!(list.scrollbar_widths.across.is_none());
        assert_eq!(list.scrollbar_widths.down, Some(hover));
        list.scrollbar_state("", None);
        assert!(list.scrollbar_widths.down.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn painted_gutters_page_and_drag_without_hitting_rows() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        use serde_json::json;

        let mut gfx = Gfx::new();
        let mut bitmap = Bitmap::new(400, 200);
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
        let mut list = List::default();
        let jobs: Vec<_> = (0..100)
            .map(|i| json!({"id":i.to_string(),"name":"item"}))
            .collect();
        list.selected.insert("0".into());
        let mut hits = Vec::new();
        crate::list::draw(
            &mut p,
            Rect::new(0., 0., 400., 200.),
            &mut list,
            &jobs,
            true,
            &mut |r, id| hits.push((r, id.to_owned())),
        );
        let target = |id: &str| hits.iter().find(|(_, key)| key == id).unwrap().0;
        let view = list.viewport;
        let x = target("list:thumb-x");
        let y = target("list:thumb-y");
        assert!(x.h >= 12. && y.w >= 12.);
        assert_eq!(x.y, view.bottom());
        assert_eq!(y.x, view.right());
        for (r, _) in hits.iter().filter(|(_, key)| key.starts_with("row:")) {
            assert!(r.right() <= y.x && r.bottom() <= x.y);
        }
        assert!(target("list:right").w > 0. && target("list:down").h > 0.);
        for action in ["list:right", "list:down", "list:left", "list:up"] {
            assert!(list.activate(action, &jobs, false, false));
            if action == "list:down" {
                assert_eq!((list.scroll_x, list.scroll_y), (view.w, view.h));
            }
        }
        assert_eq!((list.scroll_x, list.scroll_y), (0., 0.));
        assert!(list.drag_thumb("list:thumb-y", 500., view.h - y.h));
        assert_eq!(list.scroll_x, 0.);
        assert!((list.scroll_y - list.max_y).abs() < 0.01);
        assert!(list.drag_thumb("list:thumb-x", view.w - x.w, -500.));
        assert!((list.scroll_x - list.max_x).abs() < 0.01);
        assert!((list.scroll_y - list.max_y).abs() < 0.01);
        assert_eq!(list.selected.len(), 1);
        assert!(list.selected.contains("0"));
    }
}

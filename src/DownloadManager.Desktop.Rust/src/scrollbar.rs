use mdshared_ui::{
    gfx::{Painter, Rect, Rgb},
    host::{Button, Event},
};

/// A narrow painted thumb with a wider input lane. The grab point is a
/// fraction so that content changes during a drag don't detach the pointer.
#[derive(Default, Clone, Debug)]
pub(crate) struct Bar {
    geometry: Option<(Rect, Rect)>,
    hot: bool,
    grab: Option<f32>,
    paging: bool,
}

impl Bar {
    pub(crate) fn captured(&self) -> bool {
        self.grab.is_some() || self.paging
    }

    pub(crate) fn place(&mut self, track: Rect, thumb: Rect) {
        self.geometry = Some((track, thumb));
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn draw(&mut self, p: &mut Painter<'_>, track: Rect, thumb: Rect, color: Rgb) {
        self.geometry = Some((track, thumb));
        if self.hot || self.grab.is_some() {
            p.fill_a(track, color, 0.10);
            let width = (thumb.w + if self.grab.is_some() { 5. } else { 3. }).min(track.w);
            let x = (thumb.cx() - width / 2.).clamp(track.x, (track.right() - width).max(track.x));
            p.rbox(Rect::new(x, thumb.y, width, thumb.h), width / 2., color);
        } else {
            p.fill(thumb, color);
        }
    }

    pub(crate) fn event(&mut self, event: &Event, value: &mut f32, max: f32, page: f32) -> bool {
        if let Some(next) = self.offset(event, *value, max, page) {
            *value = next;
            return true;
        }
        false
    }

    pub(crate) fn offset(
        &mut self,
        event: &Event,
        current: f32,
        max: f32,
        page: f32,
    ) -> Option<f32> {
        let (track, thumb) = self.geometry?;
        let travel = track.h - thumb.h;
        let next = |y: f32, fraction: f32| {
            ((y - track.y - fraction * thumb.h) / travel.max(f32::EPSILON)).clamp(0., 1.) * max
        };
        match *event {
            Event::Press {
                x,
                y,
                button: Button::Left,
                ..
            } if track.contains(x, y) && max > 0. => {
                self.hot = true;
                if y >= thumb.y && y <= thumb.bottom() && thumb.h > 0. {
                    self.grab = Some((y - thumb.y) / thumb.h);
                    Some(current)
                } else {
                    self.paging = true;
                    Some((current + if y < thumb.y { -page } else { page }).clamp(0., max))
                }
            }
            Event::PointerMove { x, y } => {
                let hot = track.contains(x, y);
                let changed = self.hot != hot;
                self.hot = hot;
                if let Some(grab) = self.grab {
                    Some(next(y, grab))
                } else {
                    (changed || self.paging).then_some(current)
                }
            }
            Event::Release {
                x,
                y,
                button: Button::Left,
            } if self.grab.is_some() || self.paging => {
                self.hot = track.contains(x, y);
                self.paging = false;
                Some(self.grab.take().map_or(current, |grab| next(y, grab)))
            }
            Event::PointerLeave => std::mem::take(&mut self.hot).then_some(current),
            Event::Focus(false)
            | Event::Scale(_)
            | Event::PressLost {
                button: Button::Left,
            } => {
                self.hot = false;
                self.grab = None;
                self.paging = false;
                None // other controls must also see capture loss
            }
            _ => None,
        }
    }
}

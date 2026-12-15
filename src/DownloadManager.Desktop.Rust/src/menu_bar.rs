//! Pointer routing for the toolkit's ordinary (headerless) context menus.
use crate::scrollbar::Bar;
use mdshared_ui::{
    host::{Button, Event},
    scroll::scrollbar,
    submenu::Cascade,
};

#[derive(Default)]
pub(crate) struct MenuBar {
    bar: Bar,
    level: Option<usize>,
}

impl MenuBar {
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn event<T: Clone>(&mut self, menus: &mut Cascade<T>, event: &Event) -> bool {
        let level = match *event {
            Event::Press {
                button: Button::Left,
                x,
                y,
                ..
            } => {
                self.clear();
                (0..menus.depth())
                    .rev()
                    .find(|&k| menus.menu(k).is_some_and(|m| m.contains(x, y)))
            }
            Event::Release {
                button: Button::Left,
                ..
            }
            | Event::PointerMove { .. } => self.level,
            Event::PressLost { .. } | Event::Focus(false) | Event::Scale(_) | Event::Key(_) => {
                self.clear();
                return false;
            }
            _ => return false,
        };
        let Some(k) = level else { return false };
        let Some(menu) = menus.menu_mut(k) else {
            self.clear();
            return true;
        };
        let rect = menu.rect();
        // Use actual placed rows, including separators and the menu look's padding.
        let content = menu.row_rect(menu.items.len().saturating_sub(1)).bottom() - rect.y
            + menu.scroll()
            + menu.look().pad;
        let Some((track, thumb)) = scrollbar(rect, content, rect.h, menu.scroll()) else {
            let held = self.bar.captured();
            self.clear();
            return held;
        };
        self.bar.place(track, thumb);
        let Some(next) = self
            .bar
            .offset(event, menu.scroll(), content - rect.h, rect.h)
        else {
            return false;
        };
        self.level = self.bar.captured().then_some(k);
        menu.hover = None;
        menu.scroll_by(next - menu.scroll());
        menus.cancel_wait();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mdshared_text::Bitmap;
    use mdshared_ui::{
        gfx::{Gfx, Painter, Rect},
        menu::Item,
        submenu::Node,
    };

    #[test]
    fn context_track_pages_and_drag_releases_over_a_row_without_choosing_it() {
        let mut menus = Cascade::at(
            (0..32)
                .map(|i| {
                    let item = Item::new(i, "Command");
                    Node::new(if i == 4 { item.sep() } else { item })
                })
                .collect(),
            4.,
            4.,
        );
        let mut image = Bitmap::new(400, 220);
        let mut gfx = Gfx::new();
        menus.place_in(
            &mut Painter::new(&mut image, &mut gfx, 1.),
            Rect::new(0., 0., 400., 220.),
        );
        let rect = menus.menu(0).unwrap().rect();
        let x = rect.right() - 5.;
        let press = |y| Event::Press {
            x,
            y,
            button: Button::Left,
            clicks: 1,
        };
        let release = |y| Event::Release {
            x: rect.cx(),
            y,
            button: Button::Left,
        };
        let mut bar = MenuBar::default();
        assert!(bar.event(&mut menus, &press(rect.bottom() - 8.)));
        assert_eq!(menus.menu(0).unwrap().scroll(), rect.h);
        assert!(bar.event(&mut menus, &release(rect.cy())));
        assert!(bar.event(&mut menus, &press(rect.y + 6.)));
        assert!(bar.event(&mut menus, &release(rect.cy())));
        assert_eq!(menus.menu(0).unwrap().scroll(), 0.);
        assert!(bar.event(&mut menus, &press(rect.y + 7.)));
        assert!(bar.event(&mut menus, &Event::PointerMove { x: 0., y: 400. }));
        assert!(bar.event(&mut menus, &release(rect.bottom() - 9.)));
        let menu = menus.menu(0).unwrap();
        assert!(menu.row_rect(31).bottom() <= rect.bottom());
        assert!(menu.chosen().is_none());
        assert!(!bar.event(&mut menus, &Event::PointerMove { x, y: rect.y }));
    }
}

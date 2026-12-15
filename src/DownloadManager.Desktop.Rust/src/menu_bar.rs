//! Pointer routing and glass look wiring for the toolkit's ordinary (headerless) context menus.
use crate::scrollbar::Bar;
use mdshared_ui::{
    gfx::{Painter, Rect},
    host::{Button, Event},
    menu::Glass,
    scroll::scrollbar,
    submenu::Cascade,
    textarea::TextArea,
    theme::Palette,
};

pub(crate) fn apply_glass<T: Clone>(menus: &mut Cascade<T>) {
    let glass = crate::feedback::glass().then_some(Glass::DEFAULT);
    for level in 0..menus.depth() {
        if let Some(menu) = menus.menu_mut(level) {
            let mut look = menu.look();
            if look.glass != glass {
                look.glass = glass;
                menu.set_look(look);
            }
        }
    }
}

pub(crate) fn draw_textarea_menu(
    area: &mut TextArea,
    p: &mut Painter<'_>,
    pal: &Palette,
    window: Rect,
) {
    if let Some(menu) = area.menu_mut() {
        apply_glass(menu);
    }
    area.draw_menu(p, pal, window);
}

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
    use mdshared_ui::{gfx::Gfx, menu::Item, submenu::Node, theme::DARK};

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

    #[test]
    fn apply_glass_tracks_feedback_without_rerecording_blur_on_hover() {
        let mut menus = Cascade::at(
            vec![
                Node::new(Item::new(0, "Cut")),
                Node::new(Item::new(1, "Copy")),
                Node::new(Item::new(2, "Paste")),
            ],
            20.,
            20.,
        );
        let mut image = Bitmap::new(320, 220);
        let mut gfx = Gfx::new();
        let area = Rect::new(0., 0., 320., 220.);
        let now = std::time::Instant::now();

        {
            let _glass = crate::feedback::Materials::enter(true);
            apply_glass(&mut menus);
            menus.draw_in(&mut Painter::new(&mut image, &mut gfx, 1.), &DARK, area);
            assert_eq!(menus.menu(0).unwrap().look().glass, Some(Glass::DEFAULT));
            assert_eq!(menus.menu(0).unwrap().glass_taken(), 1);

            let row1 = menus.menu(0).unwrap().row_rect(1);
            assert!(menus.pointer(row1.cx(), row1.cy(), now));
            assert_eq!(menus.menu(0).unwrap().hover, Some(1));

            apply_glass(&mut menus);
            menus.draw_in(&mut Painter::new(&mut image, &mut gfx, 1.), &DARK, area);
            assert_eq!(menus.menu(0).unwrap().hover, Some(1));
            assert_eq!(menus.menu(0).unwrap().glass_taken(), 1);
        }

        {
            let _glass = crate::feedback::Materials::enter(false);
            apply_glass(&mut menus);
            menus.draw_in(&mut Painter::new(&mut image, &mut gfx, 1.), &DARK, area);
            assert_eq!(menus.menu(0).unwrap().look().glass, None);
            assert_eq!(menus.menu(0).unwrap().hover, Some(1));
        }
    }
}

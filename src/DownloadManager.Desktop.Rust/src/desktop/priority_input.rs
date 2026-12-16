use super::*;
use mdshared_ui::a11y::accesskit::{Action, NodeId};

fn is_priority_item(id: &str) -> bool {
    inspector::parse_priority_item(id).is_some()
}

impl Desktop {
    fn clear_priority_feedback(&mut self, drop_keyboard: bool) {
        if drop_keyboard {
            self.feedback.event(
                &Event::Press {
                    x: -1.,
                    y: -1.,
                    button: Button::Right,
                    clicks: 1,
                },
                &[],
            );
        }
        self.feedback.event(
            &Event::PressLost {
                button: Button::Left,
            },
            &[],
        );
    }

    #[cfg(test)]
    pub(super) fn priority_input(&mut self, event: &Event) -> bool {
        self.priority_input_with(event, |_| true)
    }

    // The menu owns pointer, keyboard, file-drop, and AccessKit input while open,
    // even outside the Inspector. Background timers and focus loss still pass through.
    pub(super) fn priority_input_with(
        &mut self,
        event: &Event,
        accepts: impl FnOnce(NodeId) -> bool,
    ) -> bool {
        if !self.inspector.priority_menu_open() {
            return false;
        }
        if !self.shell_input()
            || !self.online
            || self.hide_inspector
            || matches!(
                event,
                Event::Focus(false)
                    | Event::PressLost { .. }
                    | Event::Scale(_)
                    | Event::Resize { .. }
            )
        {
            self.inspector.dismiss_priority_menu();
            self.pressed = None;
            if self.key_focus.starts_with("inspector.priority.") {
                self.key_focus.clear();
            }
            if matches!(event, Event::Resize { .. })
                || !self.shell_input()
                || !self.online
                || self.hide_inspector
            {
                self.clear_priority_feedback(false);
            }
            return false;
        }
        match event {
            Event::PointerMove { x, y } => {
                self.pointer = (*x, *y);
                self.hover.clear();
                self.list.hover = None;
                let id = self.target(*x, *y);
                if is_priority_item(&id) {
                    self.feedback.event(event, &self.hits);
                } else {
                    self.feedback.event(&Event::PointerLeave, &[]);
                }
            }
            Event::PointerLeave => {
                self.pointer = (-1., -1.);
                self.hover.clear();
                self.list.hover = None;
                self.feedback.event(&Event::PointerLeave, &[]);
            }
            Event::Press { x, y, button, .. } => {
                self.pointer = (*x, *y);
                self.hover.clear();
                self.list.hover = None;
                let id = self.target(*x, *y);
                self.pressed = None;
                if self.key_focus.starts_with("inspector.priority.") {
                    self.key_focus.clear();
                }
                if *button == Button::Left && is_priority_item(&id) {
                    self.pressed = Some(id);
                    self.feedback.event(event, &self.hits);
                } else {
                    self.clear_priority_feedback(true);
                    if id != "inspector.priority.menu" {
                        self.inspector.dismiss_priority_menu();
                    }
                }
            }
            Event::Release { x, y, button } => {
                self.pointer = (*x, *y);
                self.hover.clear();
                self.list.hover = None;
                let id = self.target(*x, *y);
                let pressed = if *button == Button::Left {
                    self.pressed.take()
                } else {
                    None
                };
                if pressed.as_deref() == Some(&id) && is_priority_item(&id) {
                    self.command(&id);
                }
                if self.inspector.priority_menu_open()
                    && *button == Button::Left
                    && is_priority_item(&id)
                {
                    self.feedback.event(event, &self.hits);
                } else {
                    self.clear_priority_feedback(false);
                }
            }
            Event::Key(k) => {
                let had_press = self.pressed.take().is_some();
                self.hover.clear();
                self.list.hover = None;
                if had_press {
                    self.clear_priority_feedback(false);
                }
                if k.repeat && !matches!(k.name, Some(KeyName::Up | KeyName::Down)) {
                    return true;
                }
                match k.name {
                    Some(KeyName::Down | KeyName::Up | KeyName::Tab) => {
                        let keys: Vec<_> = self
                            .hits
                            .iter()
                            .map(|(_, id)| id)
                            .filter(|id| is_priority_item(id))
                            .collect();
                        if !keys.is_empty() {
                            let backwards = k.name == Some(KeyName::Up) || k.mods.shift;
                            let index = match keys.iter().position(|id| **id == self.key_focus) {
                                Some(i) if backwards => (i + keys.len() - 1) % keys.len(),
                                Some(i) => (i + 1) % keys.len(),
                                None if backwards => keys.len() - 1,
                                None => 0,
                            };
                            self.searching = false;
                            self.file_search = false;
                            self.key_focus = keys[index].clone();
                            if k.name == Some(KeyName::Tab) {
                                self.feedback.event(event, &[]);
                            } else {
                                self.feedback.navigation(event, true);
                            }
                        }
                    }
                    Some(KeyName::Enter | KeyName::Space)
                        if k.mods == Mods::default()
                            && is_priority_item(&self.key_focus)
                            && self.hits.iter().any(|(_, id)| *id == self.key_focus) =>
                    {
                        self.command(&self.key_focus.clone());
                        self.clear_priority_feedback(false);
                    }
                    Some(KeyName::Escape) => {
                        self.inspector.dismiss_priority_menu();
                        self.clear_priority_feedback(false);
                    }
                    _ => {}
                }
            }
            Event::Wheel { .. } => {
                self.pressed = None;
                self.hover.clear();
                self.list.hover = None;
                self.clear_priority_feedback(false);
                self.inspector.dismiss_priority_menu();
            }
            Event::Action(request) => {
                self.pressed = None;
                self.hover.clear();
                self.list.hover = None;
                if accepts(request.target_node)
                    && let Some(id) = crate::access::action(&self.hits, request.target_node)
                    && is_priority_item(&id)
                {
                    match request.action {
                        Action::Click => {
                            self.clear_priority_feedback(false);
                            self.feedback.event(event, &[]);
                            self.command(&id);
                        }
                        Action::Focus | Action::ScrollIntoView => {
                            self.searching = false;
                            self.file_search = false;
                            self.key_focus = id;
                            self.clear_priority_feedback(false);
                            self.feedback.event(event, &[]);
                        }
                        _ => {}
                    }
                }
            }
            Event::FileHovered(_)
            | Event::FileHoverCancelled
            | Event::FilesDropped(_)
            | Event::FileDropped(_)
            | Event::MenuKey { .. }
            | Event::Text(_)
            | Event::Preedit(_) => {}
            _ => return false,
        }
        if !self.inspector.priority_menu_open() && self.key_focus.starts_with("inspector.priority.")
        {
            self.key_focus.clear();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mdshared_ui::{
        a11y::accesskit::{Action, ActionRequest, TreeId},
        host::KeyPress,
    };
    use std::path::PathBuf;

    fn open_priority_menu(waiting: bool) -> Desktop {
        let mut ui = Desktop {
            online: true,
            hello: json!({"capabilities":["torrents"]}),
            jobs: vec![json!({
                "id":"a",
                "state":"downloading",
                "torrent":{
                    "hasMetadata":true,
                    "awaitingFileChoice":waiting,
                    "files":[{"index":1,"path":"one.txt","priority":"high","wanted":true}]
                }
            })],
            ..Default::default()
        };
        ui.list.focus = Some("a".into());
        ui.inspector.tab = 1;
        ui.inspector.torrent_controls = Some(true);
        ui.inspector.files = json!({"jobId":"a","files":[{"index":1,"path":"one.txt","priority":"high","wanted":true}]});
        assert!(ui.torrent_action("inspector.priority:1"));
        assert!(ui.inspector.priority_menu_open());
        ui.hits = vec![
            (
                Rect::new(0., 0., 80., 26.),
                "inspector.priority.high:1".into(),
            ),
            (
                Rect::new(0., 28., 80., 26.),
                "inspector.priority.low:1".into(),
            ),
            (Rect::new(100., 0., 80., 26.), "delete".into()),
            (Rect::new(200., 0., 80., 26.), "row:a".into()),
            (Rect::new(280., 0., 20., 20.), "window.close".into()),
        ];
        ui
    }

    fn key(name: KeyName) -> Event {
        Event::Key(KeyPress {
            name: Some(name),
            mods: Mods::default(),
            text: None,
            repeat: false,
        })
    }

    fn action_request(action: Action, target_id: &str) -> Event {
        Event::Action(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: mdshared_ui::a11y::id(target_id),
            data: None,
        })
    }

    fn paint_feedback(ui: &mut Desktop, rect: Rect) -> Vec<u8> {
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut image = mdshared_text::Bitmap::new(300, 60);
        let mut p = Painter::new(&mut image, &mut gfx, 1.);
        p.fill(rect, [110; 3]);
        ui.feedback.paint(&mut p, &ui.hits, true, None);
        image.pixels
    }

    #[test]
    fn outside_press_is_consumed_and_dragging_off_a_priority_never_commits() {
        let mut ui = open_priority_menu(false);
        ui.hits = vec![
            (
                Rect::new(0., 0., 80., 30.),
                "inspector.priority.low:1".into(),
            ),
            (Rect::new(100., 0., 80., 30.), "delete".into()),
        ];
        let press = |x| Event::Press {
            x,
            y: 12.,
            button: Button::Left,
            clicks: 1,
        };
        ui.key_focus = "inspector.priority.low:1".into();
        assert!(ui.priority_input(&press(12.)));
        assert!(ui.priority_input(&Event::Release {
            x: 110.,
            y: 12.,
            button: Button::Left
        }));
        assert!(ui.pressed.is_none() && ui.inspector.priority_menu_open());
        assert!(ui.priority_input(&key(KeyName::Enter)));
        assert!(ui.key_focus.is_empty() && ui.inspector.priority_menu_open());
        assert!(ui.priority_input(&press(110.)));
        assert!(!ui.inspector.priority_menu_open() && ui.pressed.is_none());
        assert!(ui.notice.is_empty() && !ui.overlay.visible() && ui.pending.is_empty());
    }

    #[test]
    fn accesskit_actions_block_background_and_allow_priority_items() {
        let mut ui = open_priority_menu(true);

        // Background Clicks are consumed and never leak to delete/overlay or window chrome.
        assert!(ui.priority_input(&action_request(Action::Click, "delete")));
        assert!(ui.priority_input(&action_request(Action::Click, "window.close")));
        assert!(ui.inspector.priority_menu_open());
        assert!(!ui.overlay.visible() && ui.notice.is_empty() && ui.pending.is_empty());

        // Stale/unaccepted AccessKit Click on a priority item is consumed without acting.
        assert!(ui.priority_input_with(
            &action_request(Action::Click, "inspector.priority.low:1"),
            |_| false
        ));
        assert!(ui.inspector.priority_menu_open());

        // Focus on a priority item moves key_focus and enables keyboard modality.
        ui.feedback.event(
            &Event::Press {
                x: 12.,
                y: 12.,
                button: Button::Left,
                clicks: 1,
            },
            &[],
        );
        assert!(ui.priority_input(&action_request(Action::Focus, "inspector.priority.low:1")));
        assert_eq!(ui.key_focus, "inspector.priority.low:1");
        {
            let _scope = ui.feedback.scope(false);
            assert!(crate::feedback::keyboard());
        }

        // Click on a priority item applies the priority and closes the menu.
        assert!(ui.priority_input(&action_request(Action::Click, "inspector.priority.low:1")));
        assert!(!ui.inspector.priority_menu_open());
        assert!(ui.key_focus.is_empty());
        assert_eq!(
            ui.inspector.start_files(&ui.jobs[0]).unwrap()["priorities"],
            json!([{"index":1,"priority":"low"}])
        );
    }

    #[test]
    fn file_drops_are_consumed_while_priority_menu_is_open() {
        let mut ui = open_priority_menu(false);
        assert!(ui.priority_input(&Event::FileHovered(PathBuf::from("sample.torrent"))));
        assert!(ui.priority_input(&Event::FileHoverCancelled));
        assert!(ui.priority_input(&Event::FileDropped(PathBuf::from("sample.torrent"))));
        assert!(ui.inspector.priority_menu_open());
        assert!(ui.add.is_none() && ui.notice.is_empty() && ui.pending.is_empty());
    }

    #[test]
    fn hover_and_press_feedback_never_leak_to_background_controls() {
        let mut ui = open_priority_menu(false);
        let delete_rect = Rect::new(100., 0., 80., 26.);
        let item_rect = Rect::new(0., 28., 80., 26.);
        let rest_delete = paint_feedback(&mut ui, delete_rect);
        let rest_item = paint_feedback(&mut ui, item_rect);

        // Hovering background toolbar button and row does not tint background or set shell hover.
        assert!(ui.priority_input(&Event::PointerMove { x: 120., y: 12. }));
        assert!(ui.hover.is_empty() && ui.list.hover.is_none());
        assert_eq!(paint_feedback(&mut ui, delete_rect), rest_delete);

        assert!(ui.priority_input(&Event::PointerMove { x: 220., y: 12. }));
        assert!(ui.hover.is_empty() && ui.list.hover.is_none());
        assert_eq!(paint_feedback(&mut ui, delete_rect), rest_delete);

        // Hovering and pressing a priority item tints the menu item, never background.
        assert!(ui.priority_input(&Event::PointerMove { x: 20., y: 40. }));
        let hover_item = paint_feedback(&mut ui, item_rect);
        assert_ne!(hover_item, rest_item);
        assert!(ui.priority_input(&Event::Press {
            x: 20.,
            y: 40.,
            button: Button::Left,
            clicks: 1,
        }));
        let pressed_item = paint_feedback(&mut ui, item_rect);
        assert_ne!(pressed_item, hover_item);

        // Dragging off onto background and releasing leaves background un-tinted.
        assert!(ui.priority_input(&Event::PointerMove { x: 120., y: 12. }));
        assert_eq!(paint_feedback(&mut ui, delete_rect), rest_delete);
        assert!(ui.priority_input(&Event::Release {
            x: 120.,
            y: 12.,
            button: Button::Left,
        }));
        assert!(ui.inspector.priority_menu_open());
        assert_eq!(paint_feedback(&mut ui, delete_rect), rest_delete);

        // Pressing background to dismiss never leaves background pressed or hovered.
        assert!(ui.priority_input(&Event::Press {
            x: 120.,
            y: 12.,
            button: Button::Left,
            clicks: 1,
        }));
        assert!(!ui.inspector.priority_menu_open());
        assert_eq!(paint_feedback(&mut ui, delete_rect), rest_delete);
    }

    #[test]
    fn arrows_after_pointer_opening_restore_focus_ring() {
        let mut ui = open_priority_menu(false);
        // Pointer press switches feedback out of keyboard traversal mode.
        ui.feedback.event(
            &Event::Press {
                x: 20.,
                y: 12.,
                button: Button::Left,
                clicks: 1,
            },
            &[],
        );
        {
            let _scope = ui.feedback.scope(false);
            assert!(!crate::feedback::keyboard());
        }

        // Down arrow focuses the first priority item and restores keyboard modality + focus ring.
        assert!(ui.priority_input(&key(KeyName::Down)));
        assert_eq!(ui.key_focus, "inspector.priority.high:1");
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut blank = mdshared_text::Bitmap::new(120, 80);
        let mut drawn = mdshared_text::Bitmap::new(120, 80);
        {
            let _scope = ui.feedback.scope(false);
            assert!(crate::feedback::keyboard());
            let mut p = Painter::new(&mut drawn, &mut gfx, 1.);
            ui.focus_frame(&mut p);
        }
        assert_ne!(drawn.pixels, blank.pixels);

        // Up arrow after pointer press also restores keyboard modality.
        ui.feedback.event(
            &Event::Press {
                x: 20.,
                y: 12.,
                button: Button::Left,
                clicks: 1,
            },
            &[],
        );
        assert!(ui.priority_input(&key(KeyName::Up)));
        assert_eq!(ui.key_focus, "inspector.priority.low:1");
        {
            let _scope = ui.feedback.scope(false);
            assert!(crate::feedback::keyboard());
        }

        // Tab after pointer press also restores keyboard modality.
        ui.feedback.event(
            &Event::Press {
                x: 20.,
                y: 12.,
                button: Button::Left,
                clicks: 1,
            },
            &[],
        );
        assert!(ui.priority_input(&key(KeyName::Tab)));
        assert_eq!(ui.key_focus, "inspector.priority.high:1");
        {
            let _scope = ui.feedback.scope(false);
            assert!(crate::feedback::keyboard());
        }
        let _ = &mut blank;
    }

    #[test]
    fn background_timers_and_focus_loss_pass_through() {
        let mut ui = open_priority_menu(false);
        ui.key_focus = "inspector.priority.low:1".into();
        ui.pressed = Some("inspector.priority.low:1".into());

        // Background Wake timer passes through without closing the menu.
        assert!(!ui.priority_input(&Event::Wake(std::time::Instant::now())));
        assert!(ui.inspector.priority_menu_open());

        // Focus loss dismisses the menu, clears priority focus/press, and passes through.
        assert!(!ui.priority_input(&Event::Focus(false)));
        assert!(!ui.inspector.priority_menu_open());
        assert!(ui.pressed.is_none());
        assert!(ui.key_focus.is_empty());

        // Resize, Scale, and PressLost also dismiss and pass through.
        for event in [
            Event::PressLost {
                button: Button::Left,
            },
            Event::Scale(1.5),
            Event::Resize { w: 900., h: 600. },
        ] {
            let mut ui = open_priority_menu(false);
            ui.key_focus = "inspector.priority.low:1".into();
            ui.pressed = Some("inspector.priority.low:1".into());
            assert!(!ui.priority_input(&event));
            assert!(!ui.inspector.priority_menu_open());
            assert!(ui.pressed.is_none());
            assert!(ui.key_focus.is_empty());
        }
    }
}

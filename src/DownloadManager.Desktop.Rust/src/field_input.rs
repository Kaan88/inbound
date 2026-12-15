//! Give a field's menu scrollbar first refusal before the toolkit activates a row.
use crate::menu_bar::{MenuBar, apply_glass};
use mdshared_ui::{
    controls::field::FramedField,
    gfx::{Painter, Rect},
    host::{Button, Cx, Event},
    textfield::{FieldArea, FieldInput as Input, FieldOutcome, TextField},
    theme::Palette,
};
use std::ops::{Deref, DerefMut};

pub(crate) struct FieldInput {
    inner: Input,
    bar: MenuBar,
}

impl Default for FieldInput {
    fn default() -> Self {
        // The toolkit omits these rows for fields without undo history.
        Self {
            inner: Input::new().undo_rows(true),
            bar: MenuBar::default(),
        }
    }
}

impl Deref for FieldInput {
    type Target = Input;

    fn deref(&self) -> &Input {
        &self.inner
    }
}

impl DerefMut for FieldInput {
    fn deref_mut(&mut self) -> &mut Input {
        &mut self.inner
    }
}

impl FieldInput {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn timer_name(mut self, name: &'static str) -> Self {
        self.inner = self.inner.timer_name(name);
        self
    }

    pub(crate) fn cancel(&mut self) -> bool {
        self.bar.clear();
        self.inner.cancel()
    }

    pub(crate) fn close_menu(&mut self) -> bool {
        self.bar.clear();
        self.inner.close_menu()
    }

    pub(crate) fn bar_event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        let handled = if let Some(menu) = self.inner.menu_mut() {
            self.bar.event(menu, event)
        } else if let Some(menu) = self.inner.edit_menu_mut() {
            self.bar.event(menu, event)
        } else {
            return false;
        };
        if handled {
            cx.request_redraw_all();
        }
        handled
    }

    fn route<M: 'static>(
        &mut self,
        cx: &mut Cx<'_, M>,
        event: &Event,
        dispatch: impl FnOnce(&mut Input, &mut Cx<'_, M>) -> FieldOutcome,
    ) -> FieldOutcome {
        if self.bar_event(cx, event) {
            return FieldOutcome::Redraw;
        }
        let outcome = dispatch(&mut self.inner, cx);
        // A secondary press can replace an open menu in a single dispatch.
        if !self.inner.menu_open()
            || matches!(
                event,
                Event::Press {
                    button: Button::Right,
                    ..
                }
            )
        {
            self.bar.clear();
        }
        outcome
    }

    pub(crate) fn on_event<M: 'static>(
        &mut self,
        cx: &mut Cx<'_, M>,
        field: &mut TextField,
        area: FieldArea,
        focused: bool,
        event: &Event,
    ) -> FieldOutcome {
        self.route(cx, event, |input, cx| {
            input.on_event(cx, field, area, focused, event)
        })
    }

    pub(crate) fn framed_event<M: 'static>(
        &mut self,
        cx: &mut Cx<'_, M>,
        field: &mut FramedField,
        rect: Rect,
        focused: bool,
        event: &Event,
    ) -> FieldOutcome {
        self.route(cx, event, |input, cx| {
            field.on_event(cx, input, rect, focused, event)
        })
    }

    pub(crate) fn draw_menu(&mut self, p: &mut Painter<'_>, pal: &Palette, window: Rect) {
        if let Some(menu) = self.inner.menu_mut() {
            apply_glass(menu);
        }
        if let Some(menu) = self.inner.edit_menu_mut() {
            apply_glass(menu);
        }
        self.inner.draw_menu(p, pal, window);
    }
}

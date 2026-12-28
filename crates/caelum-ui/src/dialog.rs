// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What every dialog does for those who use the keyboard or a screen reader:
//! focus goes into it as it opens, Tab stays inside, and it has a name.

use gpui::{
    App, Div, ElementId, FocusHandle, IntoElement, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement as _, Window, prelude::FluentBuilder as _,
};
use gpui_base::FocusTrapElement as _;

/// `layer`, which lies over the window with a dialog on it, by the id `layer`
/// has. A screen reader calls it `name`.
pub fn dialog(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    layer: Stateful<Div>,
) -> Dialog {
    Dialog {
        id: id.into(),
        name: name.into(),
        about: None,
        closing: false,
        focus: None,
        layer,
    }
}

#[derive(IntoElement)]
pub struct Dialog {
    id: ElementId,
    name: SharedString,
    about: Option<SharedString>,
    closing: bool,
    focus: Option<FocusHandle>,
    layer: Stateful<Div>,
}

impl Dialog {
    /// What a screen reader says after the name.
    pub fn about(mut self, text: impl Into<SharedString>) -> Self {
        self.about = Some(text.into());
        self
    }

    /// It fades away, and takes no more keys.
    pub fn closing(mut self, closing: bool) -> Self {
        self.closing = closing;
        self
    }

    /// What has focus while no control in it does, for a dialog that goes by
    /// that itself.
    pub fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }
}

/// What an open dialog keeps from frame to frame.
struct Inside {
    focus: FocusHandle,
    /// Focus went into it.
    entered: bool,
}

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = ElementId::from((self.id.clone(), "focus"));
        let inside = window.use_keyed_state(key, cx, |_, cx| Inside {
            focus: cx.focus_handle(),
            entered: false,
        });
        let layer = self
            .layer
            .role(gpui::Role::Dialog)
            .aria_label(self.name)
            .when_some(self.about, |layer, about| layer.aria_description(about))
            .a11y_synthetic_children(|dialog| dialog.parent_node().set_modal());
        // A tap beside a field would put away the on-screen keyboard if the
        // layer took focus, and there are no keys to keep inside.
        let touch = crate::layout::touch_screen();
        if touch && self.focus.is_none() {
            return layer.into_any_element();
        }
        if self.closing {
            inside.update(cx, |inside, _| inside.entered = false);
            return layer.into_any_element();
        }
        let (own, enters) = inside.update(cx, |inside, _| {
            let enters = !std::mem::replace(&mut inside.entered, true);
            (inside.focus.clone(), enters)
        });
        let focus = self.focus.unwrap_or(own);
        if enters && !touch {
            let focus = focus.clone();
            window.defer(cx, move |window, cx| {
                // A field in it may have focus from the start.
                if !focus.contains_focused(window, cx) {
                    window.focus(&focus, cx);
                }
            });
        }
        layer.focus_trap(self.id, &focus).into_any_element()
    }
}

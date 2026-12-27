// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The handle under the caret after a tap in a text field, to drag the caret
//! with, where the system draws one. It works as in Android's own fields: it
//! goes away by itself or as soon as the text changes, and a tap on it opens
//! the menu to paste.

use std::time::Duration;

use gpui::{
    App, Bounds, Entity, EntityId, Focusable as _, Global, Hitbox, HitboxBehavior, MouseButton,
    MouseUpEvent, Pixels, Point, Task, TouchDragEvent, TouchPhase, Window, point, size,
};
use gpui_base::input::{InputBaseState, InputModeKind};

use crate::select_handles;

/// How long the handle stays when it is left alone, as Android has it.
const STAYS: Duration = Duration::from_secs(4);
/// How far a finger on the handle moves before it is no longer a tap.
const SLOP: f64 = 8.;

struct Drag {
    from: Point<Pixels>,
    /// From the finger to the middle of the caret's line.
    grab: Point<Pixels>,
    finger: Point<Pixels>,
    moved: bool,
}

struct Insertion {
    field: EntityId,
    /// Where the caret is, and the length of the text. The handle is gone
    /// once they are something else.
    at: (usize, usize),
    drag: Option<Drag>,
    menu: bool,
    _hide: Task<()>,
}

/// The one handle there is: only one field has the caret.
#[derive(Default)]
struct Shown(Option<Insertion>);

impl Global for Shown {}

fn shown(field: EntityId, cx: &App) -> Option<&Insertion> {
    let shown = cx.try_global::<Shown>()?.0.as_ref()?;
    (shown.field == field).then_some(shown)
}

fn shown_mut(field: EntityId, cx: &mut App) -> Option<&mut Insertion> {
    shown(field, cx)?;
    cx.global_mut::<Shown>().0.as_mut()
}

/// Whether a finger drags the caret of `field`.
pub(crate) fn dragging(field: EntityId, cx: &App) -> bool {
    shown(field, cx).is_some_and(|s| s.drag.is_some())
}

/// The line of the caret that a finger drags in `field`, and the finger.
pub(crate) fn dragged<M: InputModeKind>(
    field: &Entity<InputBaseState<M>>,
    window: &Window,
    cx: &App,
) -> Option<(Bounds<Pixels>, Point<Pixels>)> {
    let id = field.entity_id();
    let drag = shown(id, cx)?.drag.as_ref().filter(|d| d.moved)?;
    let state = field.read(cx);
    let caret = caret(id, state, window, cx)?;
    // The caret does not take up all of its line.
    let height = state.line_height()?;
    let line = Bounds::new(
        point(caret.left(), caret.center().y - height / 2.),
        size(caret.size.width, height),
    );
    Some((line, drag.finger + drag.grab))
}

/// Where the caret and its handle are while the menu to paste is open.
pub(crate) fn menu<M: InputModeKind>(
    id: EntityId,
    state: &InputBaseState<M>,
    window: &Window,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    shown(id, cx).filter(|s| s.menu)?;
    let caret = caret(id, state, window, cx)?;
    Some(caret.union(&select_handles::insertion_bounds(caret, window, cx)?))
}

pub(crate) fn close_menu<M: InputModeKind>(field: &Entity<InputBaseState<M>>, cx: &mut App) {
    if shown(field.entity_id(), cx).is_some_and(|s| s.menu) {
        show(field, cx);
    }
}

/// The caret where `field` has the handle.
fn caret<M: InputModeKind>(
    id: EntityId,
    state: &InputBaseState<M>,
    window: &Window,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let shown = shown(id, cx)?;
    let geometry = state.prepaint_caret_geometry()?;
    if at(state) != Some(shown.at) || !state.focus_handle(cx).is_focused(window) {
        return None;
    }
    let caret = geometry.cursor_bounds();
    // Not for a caret that is scrolled out of sight.
    let field = geometry.input_bounds();
    let middle = caret.center();
    let slack = gpui::px(1.);
    (middle.y >= field.top()
        && middle.y <= field.bottom()
        && middle.x >= field.left() - slack
        && middle.x <= field.right() + slack)
        .then_some(caret)
}

/// Where the caret is and the length of the text, unless some is selected or
/// there is none.
fn at<M: InputModeKind>(state: &InputBaseState<M>) -> Option<(usize, usize)> {
    let (selected, length) = (state.selected_range(), state.text().len());
    (selected.is_empty() && length > 0).then_some((selected.start, length))
}

/// Shows the handle at the caret, for a while.
fn show<M: InputModeKind>(field: &Entity<InputBaseState<M>>, cx: &mut App) {
    let now = at(field.read(cx)).map(|at| {
        let timer = cx.background_executor().timer(STAYS);
        let hidden = field.downgrade();
        let hide = cx.spawn(async move |cx| {
            timer.await;
            cx.update(|cx| {
                let id = hidden.entity_id();
                if shown(id, cx).is_some_and(|s| s.drag.is_none() && !s.menu) {
                    // The task ends by itself: it must not drop itself here.
                    if let Some(gone) = cx.global_mut::<Shown>().0.take() {
                        gone._hide.detach();
                    }
                    hidden.update(cx, |_, cx| cx.notify()).ok();
                }
            });
        });
        Insertion {
            field: field.entity_id(),
            at,
            drag: None,
            menu: false,
            _hide: hide,
        }
    });
    cx.default_global::<Shown>().0 = now;
    field.update(cx, |_, cx| cx.notify());
}

/// The place for a finger at `at` that drags an end of the selection or the
/// caret: above the first row or below the last it is as good as on it. The
/// field itself would take the start or the end of the text there, wherever
/// the finger is along the row.
pub(crate) fn beside_text<M: InputModeKind>(
    state: &InputBaseState<M>,
    mut at: Point<Pixels>,
) -> Point<Pixels> {
    // A row that is not laid out is further away than the finger, which then
    // scrolls towards it.
    let row = |offset: usize| Some(state.range_to_bounds(&(offset..offset))?.center().y);
    if let Some(last) = row(state.text().len()) {
        at.y = at.y.min(last);
    }
    if let Some(first) = row(0) {
        at.y = at.y.max(first);
    }
    at
}

/// Where fingers matter to the handle: on it, and on the field.
pub(crate) struct Targets {
    handle: Option<Hitbox>,
    field: Option<Hitbox>,
}

pub(crate) fn prepaint<M: InputModeKind>(
    field: &Entity<InputBaseState<M>>,
    window: &mut Window,
    cx: &App,
) -> Targets {
    let state = field.read(cx);
    if !select_handles::has_system(cx) {
        return Targets {
            handle: None,
            field: None,
        };
    }
    let text = state.prepaint_caret_geometry().map(|g| g.input_bounds());
    let handle = caret(field.entity_id(), state, window, cx)
        .and_then(|caret| select_handles::insertion_target(caret, window, cx));
    Targets {
        field: text.map(|bounds| window.insert_hitbox(bounds, HitboxBehavior::Normal)),
        handle: handle.map(|bounds| window.insert_hitbox(bounds, HitboxBehavior::BlockMouse)),
    }
}

pub(crate) fn paint<M: InputModeKind>(
    field: &Entity<InputBaseState<M>>,
    targets: Targets,
    window: &mut Window,
    cx: &App,
) {
    if let Some(caret) = caret(field.entity_id(), field.read(cx), window, cx) {
        select_handles::paint_insertion(caret, window, cx);
    }
    if let Some(hitbox) = targets.handle {
        let field = field.downgrade();
        window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
            if phase.bubble()
                && event.phase == TouchPhase::Started
                && !window.default_prevented()
                && hitbox.is_hovered(window)
                && let Some(field) = field.upgrade()
                && let Some(caret) = caret(field.entity_id(), field.read(cx), window, cx)
            {
                window.prevent_default();
                cx.stop_propagation();
                if let Some(shown) = shown_mut(field.entity_id(), cx) {
                    shown.drag = Some(Drag {
                        from: event.position,
                        grab: caret.center() - event.position,
                        finger: event.position,
                        moved: false,
                    });
                }
                field.update(cx, |_, cx| cx.notify());
            }
        });
    }
    if let Some(hitbox) = targets.field {
        // The field put the caret there when the press began.
        let field = field.downgrade();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase.capture()
                && event.button == MouseButton::Left
                && event.click_count == 1
                && hitbox.is_hovered(window)
                && let Some(field) = field.upgrade()
                && field.read(cx).focus_handle(cx).is_focused(window)
            {
                show(&field, cx);
            }
        });
    }
}

/// Moves the caret with the finger that has the handle of `field`. Says
/// whether one has.
pub(crate) fn follow<M: InputModeKind>(
    field: &Entity<InputBaseState<M>>,
    event: &TouchDragEvent,
    cx: &mut App,
) -> bool {
    let id = field.entity_id();
    let Some(shown) = shown_mut(id, cx) else {
        return false;
    };
    let Some(drag) = &mut shown.drag else {
        return false;
    };
    if event.phase == TouchPhase::Moved {
        drag.finger = event.position;
        drag.moved |= (event.position - drag.from).magnitude() > SLOP;
        if !drag.moved {
            return true;
        }
        let to = drag.finger + drag.grab;
        let now = field.update(cx, |state, cx| {
            let (offset, _) = state.index_for_mouse_position(beside_text(state, to));
            if state.selected_range() != (offset..offset) {
                state.set_selected_range(offset..offset, cx);
            }
            // The magnifier follows even if the caret stays.
            cx.notify();
            at(state)
        });
        if let (Some(now), Some(shown)) = (now, shown_mut(id, cx)) {
            shown.at = now;
        }
        return true;
    }
    let tapped = !drag.moved && event.phase == TouchPhase::Ended;
    let menu = tapped && !shown.menu;
    show(field, cx);
    if let Some(shown) = shown_mut(id, cx) {
        shown.menu = menu;
    }
    true
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    use crate::PlatformHooks;
    use crate::ime::{EditMenu, EditMenuAction};
    use crate::select_handles::HandlePicture;
    use gpui::{
        AppContext as _, Context, Modifiers, ParentElement as _, TestAppContext, VisualTestContext,
        px,
    };
    use gpui_base::input::InputState;
    use std::{cell::RefCell, rc::Rc};

    struct Field(Entity<InputState>);

    impl gpui::Render for Field {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> impl gpui::IntoElement {
            let palette = crate::theme::Palette::get(cx);
            gpui::div().child(crate::widgets::text_field(
                "field", "Field", &self.0, &palette, window, cx,
            ))
        }
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        for _ in 0..2 {
            cx.update(|window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            });
        }
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_tap_shows_a_handle_that_moves_the_caret(cx: &mut TestAppContext) {
        cx.update(gpui_base::init);
        let menus = Rc::new(RefCell::new(Vec::<Option<EditMenu>>::new()));
        let seen = menus.clone();
        let sessions = Rc::new(RefCell::new(0));
        let started = sessions.clone();
        let hooks = PlatformHooks {
            edit_menu: Some(Rc::new(move |menu| seen.borrow_mut().push(menu))),
            select_handles: Some(Rc::new(|_| {
                let picture = || HandlePicture {
                    width: 40,
                    height: 40,
                    bgra: vec![255; 40 * 40 * 4],
                };
                Some([picture(), picture(), picture()])
            })),
            ime: Some(Rc::new(move |_, _, _| {
                *started.borrow_mut() += 1;
                let (tx, rx) = async_channel::unbounded();
                // The keyboard stays connected.
                std::mem::forget(tx);
                rx
            })),
            ..Default::default()
        };
        let mut field = None;
        let window = cx.add_window(|window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx));
            hooks.bind_input(&input, crate::ime::Field::Prose, window, cx);
            input.update(cx, |input, cx| input.set_value("hello world", window, cx));
            field = Some(input.clone());
            gpui_base::Root::new(cx.new(|_| Field(input)), window, cx)
        });
        let input = field.unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, _| window.activate_window());
        draw(&mut cx);
        let place = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| super::caret(input.entity_id(), input.read(cx), window, cx))
        };
        let caret =
            |cx: &mut VisualTestContext| input.read_with(cx, |input, _| input.selected_range());
        assert!(place(&mut cx).is_none());
        let text = cx.update(|_, cx| input.read(cx).input_bounds());
        let tap = point(text.left() + px(2.), text.center().y);
        cx.simulate_click(tap, Modifiers::default());
        draw(&mut cx);
        assert_eq!(caret(&mut cx), 0..0);
        let at = place(&mut cx).expect("the tap shows it");

        // Dragging it moves the caret, and leaves the keyboard for later.
        let before = *sessions.borrow();
        let knob = point(at.left(), at.bottom() + px(8.));
        let drag = |cx: &mut VisualTestContext, phase, to| {
            cx.simulate_event(TouchDragEvent {
                phase,
                start_position: knob,
                position: to,
            });
            draw(cx);
        };
        let beyond = point(text.right(), knob.y);
        drag(&mut cx, TouchPhase::Started, knob);
        drag(&mut cx, TouchPhase::Moved, beyond);
        assert_eq!(caret(&mut cx), 11..11);
        assert_eq!(*sessions.borrow(), before);
        drag(&mut cx, TouchPhase::Ended, beyond);
        assert_eq!(*sessions.borrow(), before + 1);
        assert!(menus.borrow().is_empty());

        // A tap on it opens the menu, and the next one closes it.
        let at = place(&mut cx).expect("it stays after a drag");
        let knob = point(at.left(), at.bottom() + px(8.));
        for open in [true, false, true] {
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                cx.simulate_event(TouchDragEvent {
                    phase,
                    start_position: knob,
                    position: knob,
                });
                draw(&mut cx);
            }
            assert_eq!(menus.borrow().last().unwrap().is_some(), open);
        }
        let menu = menus.borrow_mut().pop().unwrap().unwrap();
        assert!(!menu.copy);
        menu.picked.try_send(EditMenuAction::Closed).unwrap();
        draw(&mut cx);
        assert!(menus.borrow().last().unwrap().is_none());

        // Left alone it goes away, and typing takes it away at once.
        assert!(place(&mut cx).is_some());
        cx.executor()
            .advance_clock(STAYS + Duration::from_millis(10));
        draw(&mut cx);
        assert!(place(&mut cx).is_none());
        cx.simulate_click(tap, Modifiers::default());
        draw(&mut cx);
        assert!(place(&mut cx).is_some());
        cx.simulate_input("x");
        draw(&mut cx);
        assert!(place(&mut cx).is_none());
    }
}

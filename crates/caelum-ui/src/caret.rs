// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The caret of a text field as the system draws it, where the platform
//! hands it out. Elsewhere gpui-base draws its own.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Bounds, ContentMask, Context, Entity, Focusable as _, Global, Hsla, Pixels, Rgba, Task,
    Window, point, px, size,
};
use gpui_base::input::{InputBaseState, InputEditorStyle, InputModeKind};

use crate::select_handles::{HandlePicture, Picture};

/// A caret as the system draws it, in physical pixels.
pub struct CaretPicture {
    pub picture: HandlePicture,
    /// The empty room in the picture on each side of the line and above it.
    pub inset: (u32, u32),
}

/// Draws the system's caret in the given color (0xRRGGBB) for a line of the
/// given height in physical pixels.
pub type DrawCaret = Rc<dyn Fn(u32, u32) -> Option<CaretPicture>>;

/// How long the caret shows, and then hides, as in Android's own fields.
const BLINK: Duration = Duration::from_millis(500);

struct Drawn {
    picture: Picture,
    inset: (f32, f32),
}

struct SystemCaret {
    draw: DrawCaret,
    /// The color and the height that `drawn` is for.
    drawn_for: Option<(u32, u32)>,
    drawn: Option<Drawn>,
}

impl Global for SystemCaret {}

/// Has `field` use the caret that `draw` returns.
pub(crate) fn use_system<M: InputModeKind>(
    draw: &DrawCaret,
    field: &Entity<InputBaseState<M>>,
    cx: &mut App,
) {
    if !cx.has_global::<SystemCaret>() {
        cx.set_global(SystemCaret {
            draw: draw.clone(),
            drawn_for: None,
            drawn: None,
        });
    }
    // Hides the caret of gpui-base, which takes a color that is fully
    // transparent for one that is not set.
    let hidden = gpui::black().alpha(1e-6);
    field.update(cx, |field, _| {
        field.set_editor_style(InputEditorStyle {
            caret: hidden,
            ..Default::default()
        })
    });
}

/// When a field's caret shows: it blinks, and starts over when it moves.
struct Blink {
    /// Where the caret is, and the length of the text.
    at: Option<(usize, usize)>,
    since: web_time::Instant,
    _next: Task<()>,
}

impl Blink {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            at: None,
            since: cx.background_executor().now(),
            _next: Task::ready(()),
        }
    }

    /// Whether the caret, now `at`, shows, and how long that stays so.
    fn shows(&mut self, at: (usize, usize), cx: &App) -> (bool, Duration) {
        let now = cx.background_executor().now();
        if self.at.replace(at) != Some(at) {
            self.since = now;
        }
        phase(now - self.since)
    }
}

/// Whether the caret shows this long after it moved, and for how much longer.
fn phase(elapsed: Duration) -> (bool, Duration) {
    let period = BLINK.as_millis();
    let elapsed = elapsed.as_millis();
    let left = period - elapsed % period;
    (
        (elapsed / period).is_multiple_of(2),
        Duration::from_millis(left as u64),
    )
}

/// Paints the system's caret in `field`, which was painted before. Like
/// Android's own, it hides while text is selected.
pub(crate) fn paint<M: InputModeKind>(
    field: &Entity<InputBaseState<M>>,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    if !cx.has_global::<SystemCaret>() {
        return;
    }
    let blink = window.use_keyed_state(("caret", field.entity_id()), cx, |_, cx| Blink::new(cx));
    let state = field.read(cx);
    let selected = state.selected_range();
    let shown = state.focus_handle(cx).is_focused(window)
        && window.is_window_active()
        && selected.is_empty();
    let dragged = crate::insertion::dragging(field.entity_id(), cx);
    let at = (selected.start, state.text().len());
    let geometry = state.prepaint_caret_geometry();
    let (Some(geometry), true) = (geometry, shown) else {
        // It shows at once when it is back.
        blink.update(cx, |blink, _| {
            blink.at = None;
            blink._next = Task::ready(());
        });
        return;
    };
    let field = field.downgrade();
    let visible = blink.update(cx, |blink, cx| {
        let (visible, left) = blink.shows(at, cx);
        let timer = cx.background_executor().timer(left);
        blink._next = cx.spawn(async move |_, cx| {
            timer.await;
            field.update(cx, |_, cx| cx.notify()).ok();
        });
        visible
    });
    // A caret that a finger holds stays in sight.
    if visible || dragged {
        paint_at(
            geometry.cursor_bounds(),
            geometry.input_bounds(),
            color,
            window,
            cx,
        );
    }
}

/// Paints the caret on `line`, as much of it as is in sight in `field`.
fn paint_at(
    line: Bounds<Pixels>,
    field: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    if line.left() < field.left() - px(1.) || line.left() > field.right() + px(1.) {
        return;
    }
    let scale = window.scale_factor();
    let height = (f32::from(line.size.height) * scale).round() as u32;
    prepare(color, height, window, cx);
    let Some(drawn) = &cx.global::<SystemCaret>().drawn else {
        // Better a plain caret than none.
        window.paint_quad(gpui::fill(line, color));
        return;
    };
    let bounds = drawn.bounds(line, scale);
    // At the end of a full line the caret reaches past the field's side.
    let sight = Bounds::from_corners(
        point(bounds.left(), field.top()),
        point(bounds.right(), field.bottom()),
    );
    let image = drawn.picture.image.clone();
    window.with_content_mask(Some(ContentMask { bounds: sight }), |window| {
        if let Err(e) = window.paint_image(bounds, bounds, Default::default(), image, 0, false) {
            log::warn!("painting the caret: {e}");
        }
    });
}

/// From the left of the caret's line to the middle of what is drawn there.
pub(crate) fn middle(line: Bounds<Pixels>, scale: f32, cx: &App) -> Pixels {
    let drawn = cx
        .try_global::<SystemCaret>()
        .and_then(|c| c.drawn.as_ref());
    match drawn {
        Some(drawn) => px((drawn.picture.width / 2. - drawn.inset.0) / scale),
        None => line.size.width / 2.,
    }
}

/// Has the system draw its caret, unless it has for this color and height.
fn prepare(color: Hsla, height: u32, window: &mut Window, cx: &mut App) {
    let wanted = (u32::from(Rgba::from(color)) >> 8, height);
    let caret = cx.global_mut::<SystemCaret>();
    if caret.drawn_for == Some(wanted) {
        return;
    }
    let drawn = (caret.draw)(wanted.0, height).and_then(|caret| {
        Some(Drawn {
            picture: Picture::new(caret.picture)?,
            inset: (caret.inset.0 as f32, caret.inset.1 as f32),
        })
    });
    caret.drawn_for = Some(wanted);
    if let Some(old) = std::mem::replace(&mut caret.drawn, drawn) {
        window.drop_image(old.picture.image).ok();
    }
}

impl Drawn {
    /// Where the picture goes for its line to be on `line`, on whole pixels.
    fn bounds(&self, line: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
        let snap = |at: Pixels, back: f32| px(((f32::from(at) * scale).round() - back) / scale);
        Bounds::new(
            point(
                snap(line.left(), self.inset.0),
                snap(line.top(), self.inset.1),
            ),
            size(
                px(self.picture.width / scale),
                px(self.picture.height / scale),
            ),
        )
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    use gpui::{AppContext as _, ParentElement as _, TestAppContext, VisualTestContext};
    use gpui_base::input::InputState;
    use std::cell::RefCell;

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

    #[test]
    fn blinks_from_when_it_moved() {
        let ms = Duration::from_millis;
        assert_eq!(phase(ms(0)), (true, ms(500)));
        assert_eq!(phase(ms(499)), (true, ms(1)));
        assert_eq!(phase(ms(500)), (false, ms(500)));
        assert_eq!(phase(ms(1100)), (true, ms(400)));
    }

    #[gpui::test]
    fn the_system_draws_the_caret_of_a_focused_field(cx: &mut TestAppContext) {
        cx.update(gpui_base::init);
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        let hooks = crate::PlatformHooks {
            caret: Some(Rc::new(move |_, height| {
                seen.borrow_mut().push(height);
                Some(CaretPicture {
                    picture: HandlePicture {
                        width: 6,
                        height: height + 4,
                        bgra: vec![255; 6 * (height as usize + 4) * 4],
                    },
                    inset: (2, 2),
                })
            })),
            ..Default::default()
        };
        let mut field = None;
        let window = cx.add_window(|window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx));
            hooks.bind_input(&input, crate::ime::Field::Prose, window, cx);
            field = Some(input.clone());
            gpui_base::Root::new(cx.new(|_| Field(input)), window, cx)
        });
        let input = field.unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let draw = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            });
        };
        cx.update(|window, _| window.activate_window());
        draw(&mut cx);
        assert!(asked.borrow().is_empty(), "the field has no focus");
        input.update_in(&mut cx, |input, window, cx| {
            input.set_value("hello", window, cx);
            input.set_selected_range(0..5, cx);
            input.focus(window, cx);
        });
        draw(&mut cx);
        assert!(asked.borrow().is_empty(), "text is selected");
        input.update(&mut cx, |input, cx| input.set_selected_range(5..5, cx));
        draw(&mut cx);
        draw(&mut cx);
        assert_eq!(asked.borrow().len(), 1, "drawn once");
        cx.update(|window, cx| {
            let line = Bounds::new(point(px(50.), px(20.)), size(px(1.), px(18.)));
            let scale = window.scale_factor();
            let drawn = cx.global::<SystemCaret>().drawn.as_ref().unwrap();
            let bounds = drawn.bounds(line, scale);
            assert_eq!(bounds.left(), line.left() - px(2. / scale));
            assert_eq!(bounds.top(), line.top() - px(2. / scale));
            // The handle hangs from the middle of the line, not its left.
            assert_eq!(line.left() + middle(line, scale, cx), bounds.center().x);
        });
    }
}

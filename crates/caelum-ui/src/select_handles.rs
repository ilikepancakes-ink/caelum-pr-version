// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The handles at the ends of text selected by touch: the system's own
//! where the platform hands them out, else the ones gpui-base draws. The
//! system also has one for the caret.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Bounds, Global, Hsla, Pixels, RenderImage, Rgba, Window, point, px, size};
use gpui_base::{SelectionEdge, TouchHandle};

/// A handle as the system draws it, in physical pixels.
pub struct HandlePicture {
    pub width: u32,
    pub height: u32,
    /// Four bytes a pixel: blue, green, red and alpha, not premultiplied.
    pub bgra: Vec<u8>,
}

/// Draws the system's handles for the start and the end of a selection and
/// for the caret, in the given color (0xRRGGBB).
pub type DrawHandles = Rc<dyn Fn(u32) -> Option<[HandlePicture; 3]>>;

/// A picture ready to be painted.
pub(crate) struct Picture {
    pub(crate) image: Arc<RenderImage>,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

struct SystemHandles {
    draw: DrawHandles,
    /// The color and the window's scale that `drawn` is for.
    drawn_for: Option<(u32, f32)>,
    drawn: Option<[Picture; 3]>,
}

impl Global for SystemHandles {}

/// How far below a handle a finger still takes it. Fingers land lower than
/// they aim. With the picture, this makes a target of the usual size.
const SLACK: Pixels = px(20.);

/// Has every field use the handles that `draw` returns.
pub(crate) fn use_system(draw: &DrawHandles, cx: &mut App) {
    if !cx.has_global::<SystemHandles>() {
        cx.set_global(SystemHandles {
            draw: draw.clone(),
            drawn_for: None,
            drawn: None,
        });
    }
}

/// Has the system draw its handles, unless it has for this color and scale.
pub(crate) fn prepare(color: Hsla, window: &mut Window, cx: &mut App) {
    if !cx.has_global::<SystemHandles>() {
        return;
    }
    let wanted = (u32::from(Rgba::from(color)) >> 8, window.scale_factor());
    let handles = cx.global_mut::<SystemHandles>();
    if handles.drawn_for == Some(wanted) {
        return;
    }
    let drawn = (handles.draw)(wanted.0).and_then(|[start, end, caret]| {
        Some([
            Picture::new(start)?,
            Picture::new(end)?,
            Picture::new(caret)?,
        ])
    });
    handles.drawn_for = Some(wanted);
    for old in std::mem::replace(&mut handles.drawn, drawn)
        .into_iter()
        .flatten()
    {
        window.drop_image(old.image).ok();
    }
}

impl Picture {
    pub(crate) fn new(picture: HandlePicture) -> Option<Self> {
        let HandlePicture {
            width,
            height,
            bgra,
        } = picture;
        if width == 0 || height == 0 {
            return None;
        }
        let buffer = image::RgbaImage::from_raw(width, height, bgra)?;
        Some(Self {
            image: Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
            width: width as f32,
            height: height as f32,
        })
    }

    /// Where a handle goes: below the line, with its tip at the end of the
    /// selection. Android's own fields take the tip to be a quarter of the
    /// picture's width from its inner side.
    fn handle_bounds(
        &self,
        edge: SelectionEdge,
        caret: Bounds<Pixels>,
        scale: f32,
    ) -> Bounds<Pixels> {
        let tip = match edge {
            SelectionEdge::Start => self.width * 0.75,
            SelectionEdge::End => self.width * 0.25,
        };
        self.below(caret, tip, scale)
    }

    /// Below the line, with the point `tip` pixels from the left at `caret`.
    fn below(&self, caret: Bounds<Pixels>, tip: f32, scale: f32) -> Bounds<Pixels> {
        // On whole pixels, so that it stays sharp.
        let snap = |at: Pixels, back: f32| px((f32::from(at) * scale - back).round() / scale);
        Bounds::new(
            point(snap(caret.left(), tip), snap(caret.bottom(), 0.)),
            size(px(self.width / scale), px(self.height / scale)),
        )
    }
}

fn system(edge: SelectionEdge, cx: &App) -> Option<&Picture> {
    let [start, end, _] = cx.try_global::<SystemHandles>()?.drawn.as_ref()?;
    Some(match edge {
        SelectionEdge::Start => start,
        SelectionEdge::End => end,
    })
}

/// Whether the system draws the handles.
pub(crate) fn has_system(cx: &App) -> bool {
    cx.has_global::<SystemHandles>()
}

fn insertion(cx: &App) -> Option<&Picture> {
    let [_, _, caret] = cx.try_global::<SystemHandles>()?.drawn.as_ref()?;
    Some(caret)
}

/// Where the handle of `caret` goes, if the system has one: with its tip at
/// the caret's lower end, under the middle of what is drawn of it.
pub(crate) fn insertion_bounds(
    caret: Bounds<Pixels>,
    window: &Window,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let handle = insertion(cx)?;
    let scale = window.scale_factor();
    let mut tip = caret;
    // The caret is drawn on whole pixels too.
    tip.origin.x = px((f32::from(caret.left()) * scale).round() / scale);
    tip.origin.x += crate::caret::middle(caret, scale, cx);
    Some(handle.below(tip, handle.width / 2., scale))
}

/// Where a finger takes the caret's handle. Not on the caret itself, where a
/// second tap selects the word.
pub(crate) fn insertion_target(
    caret: Bounds<Pixels>,
    window: &Window,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let mut target = insertion_bounds(caret, window, cx)?;
    let wider = (TouchHandle::HIT_SIZE - target.size.width).max(px(0.));
    target.origin.x -= wider / 2.;
    target.size.width += wider;
    target.size.height += SLACK;
    Some(target)
}

/// Paints the handle of `caret`.
pub(crate) fn paint_insertion(caret: Bounds<Pixels>, window: &mut Window, cx: &App) {
    if let (Some(handle), Some(bounds)) = (insertion(cx), insertion_bounds(caret, window, cx)) {
        paint_picture(handle, bounds, window);
    }
}

/// Paints the handle for `edge` at the caret line box `caret`.
pub(crate) fn paint(
    edge: SelectionEdge,
    caret: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
    cx: &App,
) {
    let Some(handle) = system(edge, cx) else {
        return TouchHandle::paint(edge, caret, color, window);
    };
    let bounds = handle.handle_bounds(edge, caret, window.scale_factor());
    paint_picture(handle, bounds, window);
}

fn paint_picture(handle: &Picture, bounds: Bounds<Pixels>, window: &mut Window) {
    if let Err(e) = window.paint_image(
        bounds,
        bounds,
        Default::default(),
        handle.image.clone(),
        0,
        false,
    ) {
        log::warn!("painting a selection handle: {e}");
    }
}

/// Where a finger takes the handle: on it, or on the end of the line it is at.
pub(crate) fn hit_bounds(
    edge: SelectionEdge,
    caret: Bounds<Pixels>,
    window: &Window,
    cx: &App,
) -> Bounds<Pixels> {
    let Some(handle) = system(edge, cx) else {
        return TouchHandle::hit_bounds(edge, caret);
    };
    let line = Bounds::new(
        point(caret.left() - TouchHandle::HIT_SIZE / 2., caret.top()),
        size(TouchHandle::HIT_SIZE, caret.size.height),
    );
    let mut target = line.union(&handle.handle_bounds(edge, caret, window.scale_factor()));
    target.size.height += SLACK;
    target
}

/// How far the handles reach above and below the selected lines.
pub(crate) fn extent(window: &Window, cx: &App) -> (Pixels, Pixels) {
    match system(SelectionEdge::End, cx) {
        Some(handle) => (px(0.), px(handle.height / window.scale_factor())),
        None => (TouchHandle::EXTENT, TouchHandle::EXTENT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use std::cell::RefCell;

    struct Empty;
    impl gpui::Render for Empty {
        fn render(
            &mut self,
            _: &mut Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::Empty
        }
    }

    #[gpui::test]
    fn system_handles_hang_below_the_line(cx: &mut TestAppContext) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        let draw: DrawHandles = Rc::new(move |color| {
            seen.borrow_mut().push(color);
            let picture = || HandlePicture {
                width: 40,
                height: 40,
                bgra: vec![255; 40 * 40 * 4],
            };
            Some([picture(), picture(), picture()])
        });
        let window = cx.add_window(|_, _| Empty);
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, cx| {
            let caret = Bounds::new(point(px(100.), px(50.)), size(px(0.), px(20.)));
            assert_eq!(
                extent(window, cx),
                (TouchHandle::EXTENT, TouchHandle::EXTENT)
            );

            use_system(&draw, cx);
            let red = gpui::rgb(0xff0000).into();
            prepare(red, window, cx);
            prepare(red, window, cx);
            assert_eq!(*asked.borrow(), [0xff0000], "drawn once");
            prepare(gpui::rgb(0x0000ff).into(), window, cx);
            assert_eq!(*asked.borrow(), [0xff0000, 0x0000ff]);

            let scale = window.scale_factor();
            let side = px(40. / scale);
            assert_eq!(extent(window, cx), (px(0.), side));
            for (edge, inner) in [(SelectionEdge::Start, 0.75), (SelectionEdge::End, 0.25)] {
                let bounds = system(edge, cx).unwrap().handle_bounds(edge, caret, scale);
                assert_eq!(bounds.top(), caret.bottom());
                assert_eq!(bounds.left(), caret.left() - side * inner);
                let target = hit_bounds(edge, caret, window, cx);
                assert!(target.contains(&bounds.center()) && target.contains(&caret.center()));
                assert_eq!(target.bottom(), bounds.bottom() + SLACK);
            }
        });
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Which emojis the browser has a picture for. GPUI draws emojis on a canvas
//! with the browser's fonts, which do not say what they lack.

use wasm_bindgen::JsCast as _;
use web_sys::CanvasRenderingContext2d;

/// Side of the canvas an emoji is tried on.
const SIDE: u32 = 24;
/// What it is filled with: letters and empty boxes take this color, and
/// color pictures their own.
const FILL: ([u8; 3], &str) = ([255, 0, 255], "#ff00ff");

/// Draws an emoji out of sight, and says whether it came out in colors of
/// its own.
pub(crate) fn drawn_in_color() -> Option<impl Fn(&str) -> bool> {
    let context = context()?;
    Some(move |emoji: &str| {
        let side = f64::from(SIDE);
        context.clear_rect(0., 0., side, side);
        let pixels = context
            .fill_text(emoji, 0., side * 0.8)
            .and_then(|()| context.get_image_data(0., 0., side, side));
        match pixels {
            Ok(pixels) => has_own_colors(&pixels.data()),
            Err(e) => {
                log::warn!("cannot try an emoji: {e:?}");
                false
            }
        }
    })
}

fn context() -> Option<CanvasRenderingContext2d> {
    let canvas: web_sys::HtmlCanvasElement = web_sys::window()?
        .document()?
        .create_element("canvas")
        .ok()?
        .dyn_into()
        .ok()?;
    canvas.set_width(SIDE);
    canvas.set_height(SIDE);
    let context: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    context.set_font(&format!("{}px emoji, sans-serif", SIDE * 3 / 4));
    context.set_fill_style_str(FILL.1);
    Some(context)
}

/// Whether a full pixel (red, green, blue, alpha) is not of the color that
/// was drawn with. Those at the edges are mixed, so they do not tell.
fn has_own_colors(pixels: &[u8]) -> bool {
    let (pixels, _) = pixels.as_chunks::<4>();
    pixels
        .iter()
        .any(|[r, g, b, alpha]| *alpha == 255 && [*r, *g, *b] != FILL.0)
}

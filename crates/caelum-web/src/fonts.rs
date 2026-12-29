// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Loads fonts from the site once text needs them: see
//! `caelum_ui::missing_fonts`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use caelum_ui::missing_fonts::fonts_for;
use gpui::App;
use gpui_platform_web::canvas_fallback::classify_canvas_fallback;

pub(crate) fn load_when_missing(cx: &App) {
    // Asked for, and so not to be asked for again.
    let requested: Rc<RefCell<HashSet<&'static str>>> = Rc::default();
    cx.on_missing_glyphs(move |missing, cx| {
        for name in missing
            .iter()
            .map(|glyph| glyph.grapheme())
            // The browser draws these.
            .filter(|text| classify_canvas_fallback(text).is_none())
            .flat_map(fonts_for)
        {
            if !requested.borrow_mut().insert(name) {
                continue;
            }
            let requested = requested.clone();
            cx.spawn(async move |cx| {
                let font = match crate::fetch_font(&format!("{name}-Regular.ttf")).await {
                    Ok(font) => font,
                    Err(e) => {
                        log::warn!("{e:?}");
                        // Perhaps the network is back when text next lacks it.
                        requested.borrow_mut().remove(name);
                        return;
                    }
                };
                cx.update(|cx| match cx.text_system().add_fonts(vec![font]) {
                    Ok(()) => cx.refresh_windows(),
                    Err(e) => log::error!("cannot load {name}: {e:#}"),
                });
            })
            .detach();
        }
    })
    .detach();
}

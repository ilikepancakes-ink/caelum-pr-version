// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Room among words for pictures of any width.
//!
//! GPUI lays out text without pictures in it, and gives the places of
//! characters by where they are in the text. So the text a picture stands for
//! is laid out as other characters of the same number of bytes, in a font of
//! which none draw anything and two take the room (see
//! `scripts/emoticon-font.py`). Lines do not break between them.

/// The family of [`ROOM_FONT`].
pub const ROOM_FAMILY: &str = "Caelum Room";

/// The font itself, small enough for every build.
pub const ROOM_FONT: &[u8] = include_bytes!("../assets/emoticon/CaelumRoom.ttf");

/// Each takes half an em more than the one before, from none.
const COARSE: &[u8; 25] = b"ABCDEFGHIJKLMNOPQRSTUVWXY";
/// Each takes a 64th of an em more than the one before, from [`FINEST`].
const FINE: &[u8; 48] = b"Zabcdefghijklmnopqrstuvwxyz0123456789#&*<=>@^_`~";
const FINEST: usize = 16;
/// A 64th of an em is what widths are counted in, and a coarse step is this
/// many.
const STEP: usize = 32;

/// What to lay out in the font for a picture that is `ems` wide and stands
/// for `text`, and how wide that is, which can be a little more. `None` when
/// the text has no ASCII character to make room with, or not enough.
pub fn room(text: &str, ems: f32) -> Option<(String, f32)> {
    let wanted = ((ems * 64.).ceil().max(0.) as usize).max(FINEST);
    let coarse = |steps: usize| COARSE.get(steps).copied();
    let fine = |units: usize| FINE.get(units - FINEST).copied();
    let (wide, units) = match text.bytes().filter(u8::is_ascii).take(2).count() {
        0 => return None,
        1 if fine(wanted).is_some() => ([fine(wanted)?, 0], wanted),
        1 => {
            let steps = wanted.div_ceil(STEP);
            ([coarse(steps)?, 0], steps * STEP)
        }
        _ => {
            let steps = ((wanted - FINEST) / STEP).min(COARSE.len() - 1);
            let rest = fine(wanted - steps * STEP)?;
            ([coarse(steps)?, rest], wanted)
        }
    };
    let mut wide = wide.into_iter();
    let laid_out = text
        .chars()
        .map(|c| match c.len_utf8() {
            1 => match wide.next() {
                Some(taking) if taking != 0 => taking.into(),
                _ => COARSE[0].into(),
            },
            2 => '\u{101}',
            3 => '\u{1d00}',
            _ => '\u{10280}',
        })
        .collect();
    Some((laid_out, units as f32 / 64.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_is_as_wide_as_asked_whatever_the_text() -> anyhow::Result<()> {
        use gpui::{FontRun, HeadlessAppContext, PlatformTextSystem as _, px};
        use std::sync::Arc;

        let fonts = Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts(
            "IBM Plex Sans",
        ));
        let mut app =
            HeadlessAppContext::with_platform(fonts.clone(), Arc::new(crate::Assets), || Ok(None));
        app.update(crate::init);
        let font_id = fonts.font_id(&gpui::font(ROOM_FAMILY))?;
        let texts = [
            "x",
            "x^2",
            r"\frac{a}{b}",
            "{π}",
            "[🎉🎉]",
            r"\text{größe 中文 𝔸} \ne 0",
        ];
        for text in texts {
            for ems in [0.05, 0.3, 0.571, 0.99, 1.2, 4.66, 9.999, 12.] {
                let (laid_out, wide) = room(text, ems).unwrap();
                let boundaries = |text: &str| {
                    let at = text.char_indices().map(|(at, _)| at);
                    at.collect::<Vec<_>>()
                };
                assert_eq!(boundaries(&laid_out), boundaries(text), "{text} {ems}");
                let slack = if text.len() == 1 { 0.5 } else { 0.25 };
                assert!(wide >= ems && wide - ems < slack, "{text} {ems}: {wide}");
                let runs = [FontRun {
                    len: laid_out.len(),
                    font_id,
                }];
                let line = fonts.layout_line(&laid_out, px(64.), &runs);
                let found = f32::from(line.width) / 64.;
                assert!((found - wide).abs() < 0.01, "{text} {ems}: {found}");
            }
        }
        assert_eq!(room("π", 1.), None);
        assert_eq!(room("x^2", 14.), None);
        Ok(())
    }

    #[test]
    fn lines_break_around_the_room_and_not_in_it() {
        // Unicode's line breaking has all of these as letters or digits, so
        // a line breaks beside them only where it would beside a letter.
        for taking in COARSE.iter().chain(FINE) {
            let taking = char::from(*taking);
            assert!(
                taking.is_ascii_alphanumeric() || "#&*<=>@^_`~".contains(taking),
                "{taking}"
            );
        }
    }
}

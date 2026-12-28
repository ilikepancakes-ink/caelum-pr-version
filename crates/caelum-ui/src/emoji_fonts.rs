// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Which emojis the device draws. New ones come every year, and the fonts
//! of a system follow later or never. One that a font lacks shows as an
//! empty box, or as the emojis it is joined from, so the newer ones are
//! offered only where they turn out to be drawn.

use std::collections::HashSet;

use emojis::{Emoji, EmojiVersion, SkinTone};
use gpui::{App, LineLayout, Pixels, TextRun, Window, px};

/// The emojis up to this version are offered without asking: the fonts of
/// every platform the apps run on draw them.
const EVERYWHERE: EmojiVersion = EmojiVersion::new(14, 0);
/// The size they are laid out at to find out. Any would do.
const SIZE: Pixels = px(20.);

/// The newer emojis that the device draws.
#[derive(Default)]
pub(crate) struct Newer(HashSet<&'static str>);

impl Newer {
    /// Lays out each newer emoji to see. `draws` is for where that does not
    /// tell, as the browser draws emojis itself.
    pub fn find(draws: Option<&dyn Fn(&str) -> bool>, window: &Window, cx: &App) -> Self {
        let run = TextRun {
            len: 0,
            font: crate::theme::ui_font(cx),
            color: Default::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let lay_out = |emoji: &'static str| {
            let len = emoji.len();
            let runs = [TextRun { len, ..run.clone() }];
            window.text_system().layout_line(emoji, SIZE, &runs, None)
        };
        let usual = lay_out("😀").width;
        let drawn: HashSet<_> = newer()
            .map(Emoji::as_str)
            .filter(|emoji| {
                is_one_picture(&lay_out(emoji), usual) && draws.is_none_or(|draws| draws(emoji))
            })
            .collect();
        log::debug!(
            "{} of {} newer emojis are drawn",
            drawn.len(),
            newer().count()
        );
        Self(drawn)
    }

    /// Whether the device draws `emoji`.
    pub fn draws(&self, emoji: &'static Emoji) -> bool {
        emoji.emoji_version() <= EVERYWHERE || self.0.contains(one_of_its_tones(emoji).as_str())
    }

    /// As if the device drew these alone of the newer ones.
    #[cfg(test)]
    pub fn only(emojis: &[&'static str]) -> Self {
        Self(emojis.iter().copied().collect())
    }
}

/// The emojis to find out about: the newer ones, and those that are older
/// but whose skin tones are newer, by one of their tones.
fn newer() -> impl Iterator<Item = &'static Emoji> {
    emojis::iter()
        .flat_map(|emoji| {
            let toned = emoji.with_skin_tone(SkinTone::Light);
            std::iter::once(emoji).chain(toned.filter(|toned| *toned != emoji))
        })
        .filter(|emoji| emoji.emoji_version() > EVERYWHERE)
}

/// `emoji` in the lightest tone if it is in any: a font that draws one tone
/// draws the others.
fn one_of_its_tones(emoji: &'static Emoji) -> &'static Emoji {
    match emoji.skin_tone() {
        None | Some(SkinTone::Default) => emoji,
        Some(_) => emoji.with_skin_tone(SkinTone::Light).unwrap_or(emoji),
    }
}

/// Whether an emoji laid out alone became one color picture, about as wide
/// as the `usual` one. Glyph 0 stands for what a font lacks, and an emoji
/// made of joined ones that a font lacks becomes several, side by side.
fn is_one_picture(line: &LineLayout, usual: Pixels) -> bool {
    let mut glyphs = line.runs.iter().flat_map(|run| run.glyphs.iter());
    let mut any = false;
    glyphs.all(|glyph| {
        any = true;
        glyph.is_emoji && glyph.id.0 != 0
    }) && any
        && line.width <= usual * 1.5
}

#[cfg(test)]
mod tests {
    use gpui::{FontId, GlyphId, ShapedGlyph, ShapedGlyphs, ShapedRun, point};

    use super::*;

    fn line(glyphs: &[(u32, bool)], width: f32) -> LineLayout {
        let glyphs = glyphs.iter().map(|&(id, is_emoji)| ShapedGlyph {
            id: GlyphId(id),
            position: point(px(0.), px(0.)),
            index: 0,
            is_emoji,
        });
        LineLayout {
            width: px(width),
            runs: vec![ShapedRun {
                font_id: FontId(0),
                glyphs: ShapedGlyphs::from_vec(glyphs.collect()),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_missing_emoji_is_not_one_picture() {
        let usual = px(24.);
        assert!(is_one_picture(&line(&[(7, true)], 24.), usual));
        // Nothing, the box of a color font, and a glyph of a text font.
        assert!(!is_one_picture(&line(&[], 0.), usual));
        assert!(!is_one_picture(&line(&[(0, true)], 24.), usual));
        assert!(!is_one_picture(&line(&[(7, false)], 12.), usual));
        // The parts it is joined from.
        assert!(!is_one_picture(&line(&[(7, true), (8, true)], 48.), usual));
        let joined = [(7, true), (3, false), (8, true)];
        assert!(!is_one_picture(&line(&joined, 24.), usual));
    }

    #[test]
    fn tones_are_asked_about_once() {
        let asked: Vec<&str> = newer().map(Emoji::as_str).collect();
        let unique: HashSet<&str> = asked.iter().copied().collect();
        assert_eq!(asked.len(), unique.len());
        // New in 15.0, and wrestlers, who got their tones in 17.0.
        for (emoji, is_asked) in [
            ("🫨", true),
            ("🫷", true),
            ("🫷🏻", true),
            ("🫷🏿", false),
            ("🤼", false),
            ("🤼🏻", true),
            ("👍🏻", false),
        ] {
            assert_eq!(unique.contains(emoji), is_asked, "{emoji}");
        }

        let get = |emoji| emojis::get(emoji).unwrap();
        let newer = Newer::only(&["🤼🏻"]);
        assert!(newer.draws(get("🤼🏿")) && newer.draws(get("👍🏿")));
        assert!(!newer.draws(get("🫷🏿")) && !newer.draws(get("🫨")));
    }
}

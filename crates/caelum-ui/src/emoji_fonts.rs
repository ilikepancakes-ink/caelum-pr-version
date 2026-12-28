// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The emoji fonts, and which emojis the device draws with them. New ones come every year, and the fonts
//! of a system follow later or never. One that a font lacks shows as an
//! empty box, or as the emojis it is joined from, so the newer ones are
//! offered only where they turn out to be drawn. In the browser that goes for
//! all that are joined, as GPUI draws only some of those there.

use std::collections::HashSet;

use emojis::{Emoji, EmojiVersion, SkinTone};
use gpui::{App, LineLayout, Pixels, TextRun, Window, px};

/// The color emoji fonts of the platforms the apps run on.
pub(crate) const FAMILIES: [&str; 5] = [
    "Noto Color Emoji",
    "Apple Color Emoji",
    "Segoe UI Emoji",
    "Twemoji",
    "JoyPixels",
];

/// Loads the emoji font that Linux builds bring, where the system has none
/// that can be drawn: Fedora's is in a format that GPUI's renderer leaves
/// out. Call before opening windows.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub fn load_emoji_font(cx: &App) {
    let fonts = cx.text_system();
    if fonts
        .all_font_names()
        .iter()
        .any(|name| FAMILIES.contains(&name.as_str()))
    {
        return;
    }
    let found = places().into_iter().find_map(|path| {
        let font = std::fs::read(&path).ok()?;
        Some((path, font))
    });
    let Some((path, font)) = found else {
        log::warn!("no color emoji font: scripts/install-linux.sh installs one");
        return;
    };
    match fonts.add_fonts(vec![font.into()]) {
        Ok(()) => log::info!("Emoji font: {}", path.display()),
        Err(e) => log::error!("cannot load {}: {e:#}", path.display()),
    }
}

/// Where that font may be: beside the program, wherever its archive was
/// unpacked, and where programs keep their data.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn places() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let var = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let beside = std::env::current_exe().ok();
    let beside = beside.and_then(|program| Some(program.parent()?.parent()?.join("share")));
    let home = var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(var("HOME")?).join(".local/share")));
    let system = var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    beside
        .into_iter()
        .chain(home)
        .chain(std::env::split_paths(&system))
        .map(|share| share.join("caelum/NotoColorEmoji.ttf"))
        .collect()
}

/// The emojis up to this version need no asking: the fonts of every platform
/// the apps run on draw them.
const EVERYWHERE: EmojiVersion = EmojiVersion::new(14, 0);
/// The size they are laid out at to find out. Any would do.
const SIZE: Pixels = px(20.);

/// Joins emojis into one, such as a person and a rocket into an astronaut.
const JOINER: char = '\u{200d}';

/// The emojis that the device does not draw.
#[derive(Default)]
pub(crate) struct Missing(HashSet<&'static str>);

impl Missing {
    /// Lays out each emoji that may be missing to see. `draws` is for where
    /// that does not tell, as the browser draws emojis itself.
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
        let missing: HashSet<_> = doubtful(draws.is_some())
            .map(Emoji::as_str)
            .filter(|emoji| {
                !is_one_picture(&lay_out(emoji), usual) || draws.is_some_and(|draws| !draws(emoji))
            })
            .collect();
        log::debug!("{} emojis are not drawn", missing.len());
        Self(missing)
    }

    /// Whether the device draws `emoji`. If it lacks one tone it lacks them
    /// all, and it has none of an emoji that it lacks without.
    pub fn draws(&self, emoji: &'static Emoji) -> bool {
        let has = |tone| {
            let emoji = emoji.with_skin_tone(tone).unwrap_or(emoji);
            !self.0.contains(emoji.as_str())
        };
        has(SkinTone::Default)
            && (matches!(emoji.skin_tone(), None | Some(SkinTone::Default)) || has(SkinTone::Light))
    }

    /// As if the device drew none of the newer ones but these.
    #[cfg(test)]
    pub fn all_newer_but(drawn: &[&'static str]) -> Self {
        let newer = doubtful(false).map(Emoji::as_str);
        Self(newer.filter(|emoji| !drawn.contains(emoji)).collect())
    }
}

/// The emojis to find out about: the newer ones, among them one tone of each
/// that has newer ones, and `in_browser` the joined ones.
fn doubtful(in_browser: bool) -> impl Iterator<Item = &'static Emoji> {
    let newer = |emoji: &Emoji| emoji.emoji_version() > EVERYWHERE;
    emojis::iter().flat_map(move |emoji| {
        let joined = in_browser && emoji.as_str().contains(JOINER);
        let toned = emoji
            .with_skin_tone(SkinTone::Light)
            .filter(|toned| *toned != emoji && newer(toned));
        let plain = Some(emoji).filter(|emoji| joined || newer(emoji));
        plain.into_iter().chain(toned)
    })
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

    /// Says something where the system has one that is left out (Fedora).
    #[cfg(target_os = "linux")]
    #[test]
    fn the_emoji_fonts_of_the_system_leave_a_mark() -> anyhow::Result<()> {
        use gpui::{Font, FontFallbacks, FontRun, PlatformTextSystem as _, RenderGlyphParams};

        let fonts = gpui_wgpu::CosmicTextSystem::new("Inter");
        let inter = include_bytes!("../assets/inter/Inter-Regular.ttf");
        fonts.add_fonts(vec![inter.as_slice().into()])?;
        let installed = fonts.all_font_names();
        for family in installed.into_iter().filter(|name| name.contains("moji")) {
            let font_id = fonts.font_id(&Font {
                fallbacks: Some(FontFallbacks::from_fonts(vec![family.clone()])),
                ..gpui::font("Inter")
            })?;
            let len = "😀".len();
            let line = fonts.layout_line("😀", SIZE, &[FontRun { len, font_id }]);
            let run = &line.runs[0];
            let bounds = fonts.glyph_raster_bounds(&RenderGlyphParams {
                font_id: run.font_id,
                glyph_id: run.glyphs[0].id,
                font_size: SIZE,
                subpixel_variant: point(0, 0),
                scale_factor: 1.,
                is_emoji: run.glyphs[0].is_emoji,
                subpixel_rendering: false,
                dilation: 0,
            })?;
            assert!(bounds.size.width.0 > 0, "{family}");
        }
        Ok(())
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
        let asked: Vec<&str> = doubtful(false).map(Emoji::as_str).collect();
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
        // A couple is joined, which only the browser has trouble with. None
        // of its tones need asking about then.
        let couple = |in_browser| {
            let joined = doubtful(in_browser).filter(|e| e.name().starts_with("kiss: woman, man"));
            joined.map(Emoji::as_str).collect::<Vec<_>>()
        };
        assert_eq!(couple(true), ["👩\u{200d}❤\u{fe0f}\u{200d}💋\u{200d}👨"]);
        assert!(couple(false).is_empty());

        let get = |emoji| emojis::get(emoji).unwrap();
        let missing = Missing::all_newer_but(&["🤼🏻"]);
        assert!(missing.draws(get("🤼🏿")) && missing.draws(get("👍🏿")));
        assert!(!missing.draws(get("🫷🏿")) && !missing.draws(get("🫨")));
        let missing = Missing(couple(true).into_iter().collect());
        let toned = "👩🏿\u{200d}❤\u{fe0f}\u{200d}💋\u{200d}👨🏿";
        assert!(!missing.draws(get(toned)) && missing.draws(get("👍🏿")));
    }
}

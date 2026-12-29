// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The emoji font: Twemoji, so that emojis look the same on every device.
//! Native builds bring it, and the web build serves it.
//!
//! New emojis come every year, and the font follows later. Those it lacks are
//! not offered. In messages the system's own font stands in for them.

use emojis::{Emoji, EmojiVersion};

/// Written by `scripts/twemoji-font.py`.
#[cfg(any(test, not(target_family = "wasm")))]
pub(crate) const TWEMOJI: &[u8] = include_bytes!("../assets/twemoji/Twemoji.ttf");

/// Keep the licence with the embedded font in native builds.
#[cfg(not(target_family = "wasm"))]
#[used]
static TWEMOJI_LICENSE: &str = include_str!("../assets/twemoji/LICENSE.txt");

/// The color emoji fonts, in the order they are tried: ours, then those of
/// the platforms the apps run on.
pub(crate) const FAMILIES: [&str; 4] = [
    "Twemoji COLRv0",
    "Noto Color Emoji",
    "Apple Color Emoji",
    "Segoe UI Emoji",
];

/// The newest emojis that the font has.
const NEWEST: EmojiVersion = EmojiVersion::new(17, 0);

/// Whether the font has `emoji`. Its tones may be newer than the emoji.
pub(crate) fn has(emoji: &Emoji) -> bool {
    emoji.emoji_version() <= NEWEST
}

#[cfg(test)]
mod tests {
    use emojis::SkinTone;
    use gpui::{Font, FontFallbacks, FontRun, PlatformTextSystem, RenderGlyphParams, point, px};
    use gpui_wgpu::CosmicTextSystem;

    use super::*;

    /// Inter, with `families` for what it lacks.
    fn inter(families: &[&str]) -> Font {
        let families = families.iter().map(|&family| family.to_owned());
        Font {
            fallbacks: Some(FontFallbacks::from_fonts(families.collect())),
            ..gpui::font("Inter")
        }
    }

    fn add_inter(fonts: &CosmicTextSystem) -> anyhow::Result<()> {
        let inter = include_bytes!("../assets/inter/Inter-Regular.ttf");
        fonts.add_fonts(vec![inter.as_slice().into()])
    }

    /// Every emoji that is offered is one picture of the font, and each that
    /// is not would be none.
    #[test]
    fn the_font_has_the_emojis_that_are_offered() -> anyhow::Result<()> {
        let fonts = CosmicTextSystem::new_without_system_fonts("Inter");
        add_inter(&fonts)?;
        fonts.add_fonts(vec![TWEMOJI.into()])?;
        let font_id = fonts.font_id(&inter(&FAMILIES))?;
        let toned = |emoji: &'static Emoji| {
            let tones = [
                SkinTone::Light,
                SkinTone::MediumLight,
                SkinTone::Medium,
                SkinTone::MediumDark,
                SkinTone::Dark,
            ];
            let tones = tones.into_iter();
            tones.filter_map(move |tone| emoji.with_skin_tone(tone))
        };
        for emoji in emojis::iter().flat_map(|e| std::iter::once(e).chain(toned(e))) {
            let len = emoji.as_str().len();
            let line = fonts.layout_line(emoji.as_str(), px(20.), &[FontRun { len, font_id }]);
            let glyphs: Vec<_> = line.runs.iter().flat_map(|run| run.glyphs.iter()).collect();
            // The selector U+FE0F may stay behind as a glyph without width.
            let one_picture = glyphs.iter().all(|glyph| glyph.is_emoji && glyph.id.0 != 0)
                && line.width > px(20.)
                && line.width < px(30.);
            assert_eq!(one_picture, has(emoji), "{emoji} {}", emoji.name());
        }
        Ok(())
    }

    /// The face is a disc, 2160 of 2048 units across. The renderer once left
    /// out up to a pixel at its edges.
    #[test]
    fn emojis_are_drawn_whole() -> anyhow::Result<()> {
        let fonts = CosmicTextSystem::new_without_system_fonts("Inter");
        add_inter(&fonts)?;
        fonts.add_fonts(vec![TWEMOJI.into()])?;
        let font_id = fonts.font_id(&inter(&FAMILIES))?;
        let len = "😀".len();
        for size in 12..48u8 {
            let font_size = px(size.into());
            let line = fonts.layout_line("😀", font_size, &[FontRun { len, font_id }]);
            for variant in 0..4 {
                let params = RenderGlyphParams {
                    font_id: line.runs[0].font_id,
                    glyph_id: line.runs[0].glyphs[0].id,
                    font_size,
                    subpixel_variant: point(variant, 0),
                    scale_factor: 1.,
                    is_emoji: true,
                    subpixel_rendering: false,
                    dilation: 0,
                };
                let bounds = fonts.glyph_raster_bounds(&params)?;
                let (_, pixels) = fonts.rasterize_glyph(&params, bounds)?;
                let (pixels, _) = pixels.as_chunks::<4>();
                let drawn: f32 = pixels.iter().map(|[.., a]| f32::from(*a) / 255.).sum();
                let radius = f32::from(size) * 2160. / 2048. / 2.;
                let whole = drawn / (std::f32::consts::PI * radius * radius);
                assert!((0.98..1.01).contains(&whole), "{size} px: {whole}");
            }
        }
        Ok(())
    }

    /// Says something where the system has one that is left out (Fedora).
    #[cfg(target_os = "linux")]
    #[test]
    fn emoji_fonts_leave_a_mark() -> anyhow::Result<()> {
        let fonts = CosmicTextSystem::new("Inter");
        add_inter(&fonts)?;
        fonts.add_fonts(vec![TWEMOJI.into()])?;
        let installed = fonts.all_font_names();
        assert!(installed.iter().any(|name| name == FAMILIES[0]));
        for family in installed.iter().filter(|name| name.contains("moji")) {
            let font_id = fonts.font_id(&inter(&[family]))?;
            let len = "😀".len();
            let line = fonts.layout_line("😀", px(20.), &[FontRun { len, font_id }]);
            let run = &line.runs[0];
            let bounds = fonts.glyph_raster_bounds(&RenderGlyphParams {
                font_id: run.font_id,
                glyph_id: run.glyphs[0].id,
                font_size: px(20.),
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
}

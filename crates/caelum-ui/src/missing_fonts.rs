// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Fonts for characters that no loaded font has, which show as "NO GLYPH"
//! boxes. People put rare symbols into their names, and not even a phone's
//! own fonts have them all. GPUI tells which characters it lacked, and only
//! then is a font for them loaded.
//!
//! Native builds bring one for symbols and leave scripts to the system's
//! fonts. The browser lends GPUI none of its own but for emojis and Chinese,
//! Japanese and Korean, so the web build serves one for each script.

/// The Noto font for symbols, which native builds bring and the web serves.
#[cfg(not(target_family = "wasm"))]
const SYMBOLS: &[u8] = include_bytes!("../assets/symbols/NotoSansSymbols2-Regular.ttf");

/// Keep the licence with the embedded font in native builds.
#[cfg(not(target_family = "wasm"))]
#[used]
static SYMBOLS_LICENSE: &str = include_str!("../assets/symbols/LICENSE.txt");

const SYMBOLS_2: &str = "NotoSansSymbols2";
/// Any of these may have a symbol: their blocks are spread over all three.
const ALL_SYMBOLS: &[&str] = &[SYMBOLS_2, "NotoSansSymbols", "NotoSansMath"];

/// The first and last character of a range of blocks, and its fonts.
type Blocks = (u32, u32, &'static [&'static str]);

/// In order. Noto Sans has Latin, Greek, Cyrillic and the common marks.
const BLOCKS: &[Blocks] = &[
    (0x0530, 0x058F, &["NotoSansArmenian"]),
    (0x0590, 0x05FF, &["NotoSansHebrew"]),
    (0x0600, 0x06FF, &["NotoSansArabic"]),
    (0x0700, 0x074F, &["NotoSansSyriac"]),
    (0x0750, 0x077F, &["NotoSansArabic"]),
    (0x0780, 0x07BF, &["NotoSansThaana"]),
    (0x07C0, 0x07FF, &["NotoSansNKo"]),
    (0x0870, 0x08FF, &["NotoSansArabic"]),
    (0x0900, 0x097F, &["NotoSansDevanagari"]),
    (0x0980, 0x09FF, &["NotoSansBengali"]),
    (0x0A00, 0x0A7F, &["NotoSansGurmukhi"]),
    (0x0A80, 0x0AFF, &["NotoSansGujarati"]),
    (0x0B00, 0x0B7F, &["NotoSansOriya"]),
    (0x0B80, 0x0BFF, &["NotoSansTamil"]),
    (0x0C00, 0x0C7F, &["NotoSansTelugu"]),
    (0x0C80, 0x0CFF, &["NotoSansKannada"]),
    (0x0D00, 0x0D7F, &["NotoSansMalayalam"]),
    (0x0D80, 0x0DFF, &["NotoSansSinhala"]),
    (0x0E00, 0x0E7F, &["NotoSansThai"]),
    (0x0E80, 0x0EFF, &["NotoSansLao"]),
    (0x0F00, 0x0FFF, &["NotoSerifTibetan"]),
    (0x1000, 0x109F, &["NotoSansMyanmar"]),
    (0x10A0, 0x10FF, &["NotoSansGeorgian"]),
    (0x1200, 0x139F, &["NotoSansEthiopic"]),
    (0x13A0, 0x13FF, &["NotoSansCherokee"]),
    (0x1400, 0x167F, &["NotoSansCanadianAboriginal"]),
    (0x1680, 0x169F, &["NotoSansOgham"]),
    (0x16A0, 0x16FF, &["NotoSansRunic"]),
    (0x1780, 0x17FF, &["NotoSansKhmer"]),
    (0x1800, 0x18AF, &["NotoSansMongolian"]),
    (0x18B0, 0x18FF, &["NotoSansCanadianAboriginal"]),
    (0x1950, 0x197F, &["NotoSansTaiLe"]),
    (0x19E0, 0x19FF, &["NotoSansKhmer"]),
    (0x1B00, 0x1B7F, &["NotoSansBalinese"]),
    (0x1C50, 0x1C7F, &["NotoSansOlChiki"]),
    (0x1C90, 0x1CBF, &["NotoSansGeorgian"]),
    (0x1CD0, 0x1CFF, &["NotoSansDevanagari"]),
    (0x2000, 0x2BFF, ALL_SYMBOLS),
    (0x2C00, 0x2C5F, &["NotoSansGlagolitic"]),
    (0x2C80, 0x2CFF, &["NotoSansCoptic"]),
    (0x2D00, 0x2D2F, &["NotoSansGeorgian"]),
    (0x2D30, 0x2D7F, &["NotoSansTifinagh"]),
    (0x2D80, 0x2DDF, &["NotoSansEthiopic"]),
    (0x4DC0, 0x4DFF, ALL_SYMBOLS),
    (0xA000, 0xA4CF, &["NotoSansYi"]),
    (0xA4D0, 0xA4FF, &["NotoSansLisu"]),
    (0xA500, 0xA63F, &["NotoSansVai"]),
    (0xA6A0, 0xA6FF, &["NotoSansBamum"]),
    (0xA8E0, 0xA8FF, &["NotoSansDevanagari"]),
    (0xA980, 0xA9DF, &["NotoSansJavanese"]),
    (0xA9E0, 0xA9FF, &["NotoSansMyanmar"]),
    (0xAA60, 0xAA7F, &["NotoSansMyanmar"]),
    (0xAB00, 0xAB2F, &["NotoSansEthiopic"]),
    (0xAB70, 0xABBF, &["NotoSansCherokee"]),
    (0xFB13, 0xFB17, &["NotoSansArmenian"]),
    (0xFB1D, 0xFB4F, &["NotoSansHebrew"]),
    (0xFB50, 0xFDFF, &["NotoSansArabic"]),
    (0xFE70, 0xFEFF, &["NotoSansArabic"]),
    (0x10000, 0x100FF, &["NotoSansLinearB"]),
    (0x10100, 0x101FF, ALL_SYMBOLS),
    (0x102E0, 0x102FF, ALL_SYMBOLS),
    (0x10300, 0x1032F, &["NotoSansOldItalic"]),
    (0x10330, 0x1034F, &["NotoSansGothic"]),
    (0x10400, 0x1044F, &["NotoSansDeseret"]),
    (0x10900, 0x1091F, &["NotoSansPhoenician"]),
    (0x11FB0, 0x11FBF, &["NotoSansLisu"]),
    (0x12000, 0x1254F, &["NotoSansCuneiform"]),
    (0x13000, 0x1345F, &["NotoSansEgyptianHieroglyphs"]),
    (0x16800, 0x16A3F, &["NotoSansBamum"]),
    (0x1D000, 0x1FAFF, ALL_SYMBOLS),
    (0x1FB00, 0x1FBFF, &[SYMBOLS_2]),
];

/// The names of the fonts that may have what is missing of `text`, a
/// character with its marks.
pub fn fonts_for(text: &str) -> &'static [&'static str] {
    text.chars()
        .find_map(|c| {
            let c = c as u32;
            let at = BLOCKS.partition_point(|&(_, last, _)| last < c);
            let &(first, _, fonts) = BLOCKS.get(at)?;
            (first <= c).then_some(fonts)
        })
        .unwrap_or_default()
}

/// Loads the font for symbols once a symbol is missing.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn load_when_missing(cx: &gpui::App) {
    let mut loaded = false;
    cx.on_missing_glyphs(move |missing, cx| {
        let symbol = |text: &str| fonts_for(text).contains(&SYMBOLS_2);
        if loaded || !missing.iter().any(|glyph| symbol(glyph.grapheme())) {
            return;
        }
        loaded = true;
        log::debug!("loading the font for symbols");
        match cx.text_system().add_fonts(vec![SYMBOLS.into()]) {
            Ok(()) => cx.refresh_windows(),
            Err(e) => log::error!("cannot load the font for symbols: {e:#}"),
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_in_order() {
        assert!(BLOCKS.iter().all(|(first, last, _)| first <= last));
        assert!(BLOCKS.windows(2).all(|pair| pair[0].1 < pair[1].0));
    }

    #[test]
    fn each_script_has_its_font() {
        for (text, font) in [
            ("🎔", SYMBOLS_2),
            ("🂼", SYMBOLS_2),
            ("𝓙", "NotoSansMath"),
            ("ش", "NotoSansArabic"),
            ("क्ष", "NotoSansDevanagari"),
            ("ก", "NotoSansThai"),
            ("ᚠ", "NotoSansRunic"),
        ] {
            assert!(fonts_for(text).contains(&font), "{text}");
        }
        assert!(fonts_for("a").is_empty());
        assert!(fonts_for("中").is_empty());
        assert!(fonts_for("\u{10ffff}").is_empty());
    }

    /// The page asks for these files, so the script has to serve them all.
    #[test]
    fn the_web_build_has_every_font() {
        let script = include_str!("../../../scripts/build-web.sh");
        for font in BLOCKS.iter().flat_map(|(_, _, fonts)| *fonts) {
            assert!(
                *font == SYMBOLS_2 || script.contains(&format!("/{font}-Regular.ttf ")),
                "{font}"
            );
        }
    }

    /// A name as it is on Matrix, with symbols that Android 16 has no font for.
    #[test]
    fn the_symbols_font_fills_in_for_the_interface_font() {
        use gpui::PlatformTextSystem as _;
        let fonts = gpui_wgpu::CosmicTextSystem::new_without_system_fonts("Inter");
        let inter = include_bytes!("../assets/inter/Inter-Regular.ttf");
        fonts.add_fonts(vec![inter.into()]).unwrap();
        let font_id = fonts.font_id(&gpui::font("Inter")).unwrap();
        let missing = || {
            let name = "Jason🎔🂼";
            let len = name.len();
            let line = fonts.layout_line(name, gpui::px(14.), &[gpui::FontRun { len, font_id }]);
            let glyphs = line.runs.iter().flat_map(|run| run.glyphs.iter());
            glyphs.filter(|glyph| glyph.id.0 == 0).count()
        };
        assert_eq!(missing(), 2);
        fonts.add_fonts(vec![SYMBOLS.into()]).unwrap();
        assert_eq!(missing(), 0);
    }
}

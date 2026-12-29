// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Colors and the light/dark switch, built on gpui-base's semantic tokens.

use gpui::{App, Hsla, SharedString, WindowAppearance, hsla};
use gpui_base::{ColorTokens, Theme, ThemeAppearance};

/// The tokens: a neutral gray ramp, and the app's one accent (see
/// [`caelum_core::AppInfo::accent`]), reserved for primary actions, active
/// indicators, mention badges, links and the focus ring. Hover and selection
/// stay neutral.
mod gray {
    pub const G0: u32 = 0xFFFFFF;
    pub const G50: u32 = 0xF3F3F4;
    pub const G75: u32 = 0xECECEE;
    pub const G100: u32 = 0xE8E8EA;
    pub const G150: u32 = 0xE1E1E4;
    pub const G200: u32 = 0xDADADD;
    pub const G250: u32 = 0xD6D6DA;
    pub const G280: u32 = 0xB0B0B6;
    pub const G300: u32 = 0xA2A2A8;
    pub const G350: u32 = 0x96969C;
    pub const G400: u32 = 0x808086;
    pub const G450: u32 = 0x77777D;
    pub const G480: u32 = 0x64646A;
    pub const G500: u32 = 0x5E5E64;
    pub const G550: u32 = 0x505056;
    pub const G600: u32 = 0x3A3A3F;
    pub const G650: u32 = 0x333336;
    pub const G700: u32 = 0x2E2E32;
    pub const G750: u32 = 0x222225;
    pub const G850: u32 = 0x1B1B1D;
    pub const G900: u32 = 0x141415;
}

use gray::*;

/// A color with its alpha, for the translucent tokens.
#[derive(Clone, Copy)]
struct Rgba(u32, f32);

const fn solid(hex: u32) -> Rgba {
    Rgba(hex, 1.)
}

/// `hex` with `percent` of `other` mixed in.
const fn mix(hex: u32, other: u32, percent: u32) -> u32 {
    let mut out = 0;
    let mut shift = 0;
    while shift < 24 {
        let (a, b) = ((hex >> shift) & 0xFF, (other >> shift) & 0xFF);
        out |= ((a * (100 - percent) + b * percent + 50) / 100) << shift;
        shift += 8;
    }
    out
}

/// One theme's semantic tokens.
struct Scheme {
    surface_rail: Rgba,
    surface_sidebar: Rgba,
    surface_chat: Rgba,
    /// Menus, popovers and dialogs.
    surface_raised: Rgba,
    /// The composer and other fields.
    surface_field: Rgba,
    text_primary: Rgba,
    text_secondary: Rgba,
    text_muted: Rgba,
    text_disabled: Rgba,
    border: Rgba,
    border_strong: Rgba,
    /// The outline that alone shows where a control is, such as a radio
    /// button's circle.
    border_control: Rgba,
    fill_hover: Rgba,
    fill_selected: Rgba,
    /// The same on `surface_raised`, which `fill_selected` is too close to in
    /// the dark.
    fill_selected_raised: Rgba,
    fill_avatar: Rgba,
    fill_skeleton: Rgba,
    accent: Rgba,
    accent_hover: Rgba,
    accent_active: Rgba,
    /// Behind a reacted pill or a mention.
    accent_subtle: Rgba,
    on_accent: Rgba,
    danger: Rgba,
    danger_subtle: Rgba,
    warning: Rgba,
    warning_subtle: Rgba,
    success: Rgba,
    /// Part of the token set; nothing fills with it yet.
    #[allow(dead_code)]
    success_subtle: Rgba,
    on_status: Rgba,
    scrim: Rgba,
}

const WHITE: u32 = 0xFFFFFF;
const BLACK: u32 = 0x000000;

const fn light(accent: u32) -> Scheme {
    Scheme {
        surface_rail: solid(G100),
        surface_sidebar: solid(G50),
        surface_chat: solid(G0),
        surface_raised: solid(G0),
        surface_field: solid(G50),
        text_primary: solid(G850),
        text_secondary: solid(G550),
        text_muted: solid(G480),
        text_disabled: solid(G300),
        border: solid(G200),
        border_strong: solid(G300),
        border_control: solid(G400),
        fill_hover: Rgba(0x141415, 0.05),
        fill_selected: solid(G150),
        fill_selected_raised: solid(G150),
        fill_avatar: solid(G250),
        fill_skeleton: solid(G100),
        accent: solid(accent),
        accent_hover: solid(mix(accent, BLACK, 20)),
        accent_active: solid(mix(accent, BLACK, 39)),
        accent_subtle: solid(mix(accent, WHITE, 88)),
        on_accent: solid(G0),
        danger: solid(0xB3382C),
        danger_subtle: solid(0xFBECEA),
        warning: solid(0x8A5A00),
        warning_subtle: solid(0xFBF1DC),
        success: solid(0x2F7D4F),
        success_subtle: solid(0xE5F3EA),
        on_status: solid(G0),
        scrim: Rgba(0x141415, 0.45),
    }
}

const fn dark(accent: u32) -> Scheme {
    Scheme {
        surface_rail: solid(G900),
        surface_sidebar: solid(G850),
        surface_chat: solid(G750),
        surface_raised: solid(0x2A2A2E),
        surface_field: solid(G850),
        text_primary: solid(G75),
        text_secondary: solid(G280),
        text_muted: solid(G350),
        text_disabled: solid(G500),
        border: solid(G650),
        border_strong: solid(G550),
        border_control: solid(G450),
        fill_hover: Rgba(0xFFFFFF, 0.06),
        fill_selected: solid(G700),
        fill_selected_raised: solid(0x434348),
        fill_avatar: solid(G600),
        fill_skeleton: solid(G700),
        accent: solid(accent),
        accent_hover: solid(mix(accent, WHITE, 17)),
        accent_active: solid(mix(accent, WHITE, 37)),
        accent_subtle: Rgba(accent, 0.14),
        on_accent: solid(mix(accent, BLACK, 84)),
        danger: solid(0xFF8A80),
        danger_subtle: Rgba(0xFF8A80, 0.14),
        warning: solid(0xF2B84B),
        warning_subtle: Rgba(0xF2B84B, 0.14),
        success: solid(0x6FD08F),
        success_subtle: Rgba(0x6FD08F, 0.14),
        on_status: solid(G900),
        scrim: Rgba(0, 0.6),
    }
}

fn scheme(is_dark: bool) -> Scheme {
    let (on_light, on_dark) = caelum_core::app().accent;
    if is_dark {
        dark(on_dark)
    } else {
        light(on_light)
    }
}

fn color(token: Rgba) -> Hsla {
    let c: Hsla = gpui::rgb(token.0).into();
    c.alpha(token.1)
}

/// Which theme the user wants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    /// Whichever the system uses.
    #[default]
    System,
    Light,
    Dark,
}

/// What decides on the theme.
#[derive(Default)]
struct Wanted {
    choice: ThemeChoice,
    system_dark: bool,
}

impl gpui::Global for Wanted {}

/// Follows the system appearance, unless the user chose a theme.
pub fn apply(appearance: WindowAppearance, cx: &mut App) {
    cx.default_global::<Wanted>().system_dark = matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    apply_wanted(cx);
}

/// Uses the theme the user chose from now on.
pub fn choose(choice: ThemeChoice, cx: &mut App) {
    cx.default_global::<Wanted>().choice = choice;
    apply_wanted(cx);
}

fn apply_wanted(cx: &mut App) {
    let wanted = cx.default_global::<Wanted>();
    let dark = match wanted.choice {
        ThemeChoice::System => wanted.system_dark,
        ThemeChoice::Light => false,
        ThemeChoice::Dark => true,
    };
    let theme = Theme::global_mut(cx);
    theme.appearance = if dark {
        ThemeAppearance::Dark
    } else {
        ThemeAppearance::Light
    };
    let s = scheme(dark);
    // gpui-base's tokens, as its own widgets read them. `muted` fills
    // quiet controls; `accent` is the neutral hover wash.
    let mut colors = if dark {
        ColorTokens::dark()
    } else {
        ColorTokens::light()
    };
    colors.background = color(s.surface_chat);
    colors.foreground = color(s.text_primary);
    colors.surface = color(s.surface_raised);
    colors.surface_foreground = color(s.text_primary);
    colors.primary = color(s.accent);
    colors.primary_foreground = color(s.on_accent);
    colors.secondary = color(s.surface_field);
    colors.secondary_foreground = color(s.text_primary);
    colors.muted = color(s.fill_skeleton);
    colors.muted_foreground = color(s.text_secondary);
    colors.accent = color(s.fill_hover);
    colors.accent_foreground = color(s.text_primary);
    colors.destructive = color(s.danger);
    colors.destructive_foreground = color(s.on_status);
    colors.border = color(s.border);
    colors.input = color(s.border);
    colors.ring = color(s.accent);
    colors.selection = color(s.accent).alpha(0.3);
    crate::widgets::set_focus_ring(color(s.surface_chat), colors.ring);
    theme.tokens.colors = colors;
    cx.refresh_windows();
}

/// The font of the interface, with what stands in where it has no glyph.
pub fn ui_font(cx: &App) -> gpui::Font {
    gpui::Font {
        fallbacks: Some(font_fallbacks()),
        ..gpui::font(Theme::global(cx).tokens.typography.sans.clone())
    }
}

/// Fonts tried, in order, for characters the UI font lacks. The color emoji
/// fonts come first: otherwise Linux finds monochrome smileys in DejaVu Sans
/// and other text fonts before it, and the picker mixes outlines with color.
fn font_fallbacks() -> gpui::FontFallbacks {
    gpui::FontFallbacks::from_fonts(crate::emoji_fonts::FAMILIES.map(String::from).to_vec())
}

/// The distances that repeat, in logical pixels. [`crate::layout`] has what
/// is laid out by them.
pub mod space {
    /// From a pane's edge to its text.
    pub const GUTTER: f32 = 16.;
    /// How high a pane's header is, and what stands beside or in place of it.
    pub const HEADER: f32 = 48.;
    /// The least a finger needs.
    pub const TOUCH: f32 = 44.;
    /// The side of an icon button.
    pub const ICON_BUTTON: f32 = 32.;
    /// From a pane's edge to the middle of the icon buttons that stand
    /// there, which puts their icons on the gutter.
    pub const ICON_COLUMN: f32 = 24.;
    /// How high a field is, and a button beside it.
    pub const FIELD: f32 = 36.;
    /// Beside a button's words.
    pub const BUTTON_PADDING: f32 = 12.;
    /// How high a chip is.
    pub const CHIP: f32 = 28.;
    /// Beside a chip's words.
    pub const CHIP_PADDING: f32 = 8.;
    /// Between chips.
    pub const CHIP_GAP: f32 = 8.;
    /// How wide a card in a message gets.
    pub const CARD_WIDTH: f32 = 420.;
    /// The rounding of that card and of the tile in it.
    pub const CARD_RADIUS: f32 = 8.;
}

/// The type scale, from the tokens: 11px details and category labels,
/// 12.5px secondary lines, 14px message text and names, 16px titles. Two
/// weights only, regular and medium.
pub trait Type: gpui::Styled + Sized {
    /// Times, counts, badges and category labels.
    fn t_meta(self) -> Self {
        self.text_size(crate::zoom::px(11.))
            .line_height(crate::zoom::px(14.))
    }
    /// Secondary lines: previews, explanations, labels.
    fn t_small(self) -> Self {
        self.text_size(crate::zoom::px(12.5))
            .line_height(crate::zoom::px(18.))
    }
    /// Message text.
    fn t_body(self) -> Self {
        self.text_size(crate::zoom::px(14.))
            .line_height(crate::zoom::px(20.))
    }
    /// Names in lists.
    fn t_name(self) -> Self {
        self.text_size(crate::zoom::px(14.))
            .line_height(crate::zoom::px(18.))
    }
    /// A pane's title.
    fn t_title(self) -> Self {
        self.text_size(crate::zoom::px(16.))
            .line_height(crate::zoom::px(21.))
            .font_weight(gpui::FontWeight::MEDIUM)
    }
    /// Digits to read out or type on another device.
    fn t_code(self) -> Self {
        self.text_size(crate::zoom::px(24.))
            .line_height(crate::zoom::px(38.))
    }
    /// A dialog's or screen's heading.
    fn t_heading(self) -> Self {
        self.text_size(crate::zoom::px(20.))
            .line_height(crate::zoom::px(26.))
            .font_weight(gpui::FontWeight::MEDIUM)
    }
}

impl<T: gpui::Styled> Type for T {}

/// The web page loads these same files alongside the WebAssembly module.
#[cfg(not(target_family = "wasm"))]
const INTER: &[&[u8]] = &[
    include_bytes!("../assets/inter/Inter-Regular.ttf"),
    include_bytes!("../assets/inter/Inter-Medium.ttf"),
    include_bytes!("../assets/inter/Inter-SemiBold.ttf"),
    include_bytes!("../assets/inter/Inter-Bold.ttf"),
    include_bytes!("../assets/inter/Inter-Italic.ttf"),
    include_bytes!("../assets/inter/Inter-BoldItalic.ttf"),
];

/// Keep the licence with the embedded fonts in native builds.
#[cfg(not(target_family = "wasm"))]
#[used]
static INTER_LICENSE: &str = include_str!("../assets/inter/LICENSE.txt");

/// The family of [`EMOTICON_FONT`].
pub const EMOTICON_FAMILY: &str = "Caelum Emoticon";

/// Draws nothing: a custom emoji's `:shortcode:` takes the room of its
/// picture in it (see `scripts/emoticon-font.py`). Small enough for every
/// build, the web's too.
pub const EMOTICON_FONT: &[u8] = include_bytes!("../assets/emoticon/CaelumEmoticon.ttf");

/// Register the UI faces before opening any windows or choosing a fallback
/// for systems without a monospace font.
pub fn apply_ui_font(cx: &mut App) {
    if let Err(error) = cx.text_system().add_fonts(vec![
        std::borrow::Cow::Borrowed(EMOTICON_FONT),
        std::borrow::Cow::Borrowed(crate::room::ROOM_FONT),
    ]) {
        log::error!("cannot load the fonts that make room for pictures: {error:#}");
    }
    #[cfg(not(target_family = "wasm"))]
    if let Err(error) = cx.text_system().add_fonts(
        INTER
            .iter()
            .chain([&crate::emoji_fonts::TWEMOJI])
            .map(|&bytes| std::borrow::Cow::Borrowed(bytes))
            .collect(),
    ) {
        log::error!("cannot load the bundled fonts: {error:#}");
    }
    Theme::global_mut(cx).tokens.typography.sans = "Inter".into();
    if let Some(family) = mono_font_family(cx) {
        log::info!("Monospace font: {family}");
        Theme::global_mut(cx).tokens.typography.mono = family;
    }
}

/// A monospace font the system has, when the theme's is missing; the
/// sans-serif font when there is none.
fn mono_font_family(cx: &App) -> Option<SharedString> {
    let installed = cx.text_system().all_font_names();
    let has = |family: &str| installed.iter().any(|name| name == family);
    let typography = &Theme::global(cx).tokens.typography;
    if has(&typography.mono) {
        return None;
    }
    let mono = desktop_font("monospace")
        .into_iter()
        .chain(
            [
                "Droid Sans Mono",
                "Roboto Mono",
                "DejaVu Sans Mono",
                "Noto Sans Mono",
                "Liberation Mono",
                "Cascadia Mono",
                "Consolas",
                "Menlo",
            ]
            .map(String::from),
        )
        .find(|family| has(family))
        .map(SharedString::from);
    Some(mono.unwrap_or_else(|| typography.sans.clone()))
}

/// The desktop's font for a generic family such as `monospace`.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn desktop_font(generic: &str) -> Option<String> {
    fontconfig::Fontconfig::new()
        .and_then(|fc| fc.find(generic, None))
        .map(|font| font.name)
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn desktop_font(_: &str) -> Option<String> {
    None
}

/// The colors views use, read once per render. The first group keeps the
/// names the views were written with; the second names the tokens.
#[derive(Clone, Copy)]
pub struct Palette {
    /// The chat surface, behind the timeline.
    pub background: Hsla,
    pub foreground: Hsla,
    /// Raised surfaces: cards, menus and dialogs.
    pub surface: Hsla,
    /// A quiet neutral fill for controls and placeholders.
    pub muted: Hsla,
    /// Secondary text.
    pub muted_foreground: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    /// The neutral wash under the pointer.
    pub accent: Hsla,
    pub destructive: Hsla,
    pub destructive_foreground: Hsla,
    pub border: Hsla,
    pub input: Hsla,
    pub ring: Hsla,
    /// The accent as text or an icon: links and active indicators.
    pub brand: Hsla,
    /// The accent under the pointer and while pressed.
    pub primary_hover: Hsla,
    pub primary_pressed: Hsla,
    /// What is selected: neutral.
    pub brand_wash: Hsla,
    /// Behind the conversation list.
    pub sidebar: Hsla,
    /// Menus and pickers that float over the rest.
    pub elevated: Hsla,
    /// The quietest text: times and day separators.
    pub faint: Hsla,
    pub success: Hsla,
    /// Warnings: amber, for what needs attention but is not an error.
    pub warning: Hsla,
    /// The space rail at the far edge.
    pub rail: Hsla,
    /// The composer and other fields.
    pub field: Hsla,
    pub disabled: Hsla,
    pub border_strong: Hsla,
    /// The outline that alone shows where a control is.
    pub border_control: Hsla,
    pub fill_hover: Hsla,
    pub fill_selected: Hsla,
    /// The same on `elevated`.
    pub fill_selected_raised: Hsla,
    /// Behind the initials of a room.
    pub avatar: Hsla,
    pub accent_subtle: Hsla,
    pub danger_subtle: Hsla,
    pub warning_subtle: Hsla,
    pub scrim: Hsla,
    pub dark: bool,
}

fn luminance(color: Hsla) -> f32 {
    fn linear(v: f32) -> f32 {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }
    let rgb = color.to_rgb();
    0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b)
}

/// `color`, lighter or darker until its luminance is `light`: hues of one
/// lightness are not as light as each other to the eye.
fn as_light_as(light: f32, color: Hsla) -> Hsla {
    let (mut low, mut high) = (0., 1.);
    for _ in 0..8 {
        let l = (low + high) / 2.;
        if luminance(Hsla { l, ..color }) < light {
            low = l;
        } else {
            high = l;
        }
    }
    Hsla { l: high, ..color }
}

/// How many tints there are for the avatars of people.
const HUES: u32 = 12;

/// `ink`, as much lighter or darker as it takes to read text of it on `fill`.
pub fn legible(ink: Hsla, fill: Hsla) -> Hsla {
    /// The least contrast, as WCAG 2 asks for (level AA).
    const LEAST: f32 = 4.5;
    let fill = luminance(fill);
    let reads = |ink: Hsla| {
        let ink = luminance(ink);
        (ink.max(fill) + 0.05) / (ink.min(fill) + 0.05) >= LEAST
    };
    if reads(ink) {
        return ink;
    }
    // Black or white, the one further from `fill`, can always be read on it.
    let (mut far, mut near) = (if fill > 0.179 { 0. } else { 1. }, ink.l);
    for _ in 0..6 {
        let l = (far + near) / 2.;
        if reads(Hsla { l, ..ink }) {
            far = l;
        } else {
            near = l;
        }
    }
    Hsla { l: far, ..ink }
}

pub fn contrasting_ink(fill: Hsla) -> Hsla {
    // The crossover of the black and white contrast ratios.
    if luminance(fill) > 0.179 {
        gpui::black()
    } else {
        gpui::white()
    }
}

impl Palette {
    pub fn get(cx: &App) -> Self {
        let theme = Theme::global(cx);
        let dark = theme.appearance == ThemeAppearance::Dark;
        Self::of(&scheme(dark), dark)
    }

    fn of(s: &Scheme, dark: bool) -> Self {
        Self {
            background: color(s.surface_chat),
            foreground: color(s.text_primary),
            surface: color(s.surface_raised),
            muted: color(s.fill_skeleton),
            muted_foreground: color(s.text_secondary),
            primary: color(s.accent),
            primary_foreground: color(s.on_accent),
            accent: color(s.fill_hover),
            destructive: color(s.danger),
            destructive_foreground: color(s.on_status),
            border: color(s.border),
            input: color(s.border),
            ring: color(s.accent),
            brand: color(s.accent),
            primary_hover: color(s.accent_hover),
            primary_pressed: color(s.accent_active),
            brand_wash: color(s.fill_selected),
            sidebar: color(s.surface_sidebar),
            elevated: color(s.surface_raised),
            faint: color(s.text_muted),
            success: color(s.success),
            warning: color(s.warning),
            rail: color(s.surface_rail),
            field: color(s.surface_field),
            disabled: color(s.text_disabled),
            border_strong: color(s.border_strong),
            border_control: color(s.border_control),
            fill_hover: color(s.fill_hover),
            fill_selected: color(s.fill_selected),
            fill_selected_raised: color(s.fill_selected_raised),
            avatar: color(s.fill_avatar),
            accent_subtle: color(s.accent_subtle),
            danger_subtle: color(s.danger_subtle),
            warning_subtle: color(s.warning_subtle),
            scrim: color(s.scrim),
            dark,
        }
    }

    /// The fill behind the initials of the person at `address`: a soft tint,
    /// the same wherever they show, which tells people without a picture
    /// apart at a glance. Their name says who they are.
    pub fn person(&self, address: &str) -> Hsla {
        // FNV-1a: any that spreads addresses over the hues does.
        let hash = address.bytes().fold(0x811C_9DC5_u32, |hash, byte| {
            (hash ^ u32::from(byte.to_ascii_lowercase())).wrapping_mul(0x0100_0193)
        });
        let hue = ((hash >> 16) ^ hash) % HUES;
        let (saturation, light) = if self.dark {
            (0.30, 0.07)
        } else {
            (0.48, 0.70)
        };
        as_light_as(light, hsla(hue as f32 / HUES as f32, saturation, 0.5, 1.))
    }

    /// The dot color for a contact's availability.
    pub fn presence(&self, presence: caelum_core::Presence) -> Hsla {
        use caelum_core::Presence;
        match presence {
            Presence::Online => self.success,
            Presence::Away => self.warning,
            Presence::Busy => self.destructive,
            Presence::Offline => self.faint,
        }
    }

    /// The popover shadow: a soft offset drop and a tight contact shadow.
    pub fn popover_shadow(&self) -> Vec<gpui::BoxShadow> {
        let (far, near) = if self.dark { (0.5, 0.4) } else { (0.12, 0.08) };
        vec![
            gpui::BoxShadow {
                color: gpui::black().opacity(far),
                offset: gpui::point(crate::zoom::px(0.), crate::zoom::px(8.)),
                blur_radius: crate::zoom::px(24.),
                spread_radius: crate::zoom::px(0.),
                inset: false,
            },
            gpui::BoxShadow {
                color: gpui::black().opacity(near),
                offset: gpui::point(crate::zoom::px(0.), crate::zoom::px(2.)),
                blur_radius: crate::zoom::px(6.),
                spread_radius: crate::zoom::px(0.),
                inset: false,
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcode_makes_room_for_a_picture_a_line_tall() -> anyhow::Result<()> {
        use gpui::{FontRun, HeadlessAppContext, PlatformTextSystem as _, px};
        use std::sync::Arc;

        let fonts = Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts(
            "IBM Plex Sans",
        ));
        let mut app =
            HeadlessAppContext::with_platform(fonts.clone(), Arc::new(crate::Assets), || Ok(None));
        app.update(crate::init);
        let emoticon = fonts.font_id(&gpui::font(EMOTICON_FAMILY))?;
        let inter = fonts.font_id(&gpui::font("Inter"))?;
        let line = |text: &str, font_id| {
            let runs = [FontRun {
                len: text.len(),
                font_id,
            }];
            fonts.layout_line(text, px(14.), &runs)
        };
        let words = line("Thanks", inter);
        for shortcode in [":ok:", ":party_parrot:", ":a-b_c.d+1:"] {
            let room = line(shortcode, emoticon);
            assert!(
                (f32::from(room.width) - 14. * 1.4).abs() < 0.05,
                "{shortcode}"
            );
            assert_eq!((room.ascent, room.descent), (words.ascent, words.descent));
        }
        Ok(())
    }

    #[test]
    fn inter_faces_resolve_without_system_fonts() -> anyhow::Result<()> {
        use gpui::{FontStyle, FontWeight, HeadlessAppContext, PlatformTextSystem as _};
        use std::sync::Arc;

        let fonts = Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts(
            "IBM Plex Sans",
        ));
        let mut app =
            HeadlessAppContext::with_platform(fonts.clone(), Arc::new(crate::Assets), || Ok(None));
        let family = app.update(|cx| {
            crate::init(cx);
            Theme::global(cx).tokens.typography.sans
        });
        assert_eq!(family.as_str(), "Inter");
        for (weight, style) in [
            (FontWeight::NORMAL, FontStyle::Normal),
            (FontWeight::MEDIUM, FontStyle::Normal),
            (FontWeight::SEMIBOLD, FontStyle::Normal),
            (FontWeight::BOLD, FontStyle::Normal),
            (FontWeight::NORMAL, FontStyle::Italic),
            (FontWeight::BOLD, FontStyle::Italic),
        ] {
            let id = fonts.font_id(&gpui::Font {
                weight,
                style,
                ..gpui::font(family.clone())
            })?;
            assert_eq!(fonts.font_weight_and_style(id)?, (weight, style));
        }
        Ok(())
    }

    #[test]
    fn a_senders_color_can_be_read_wherever_it_lands() {
        let shades = [0x000000, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0xffff00];
        let shades = shades.map(|color| Hsla::from(gpui::rgb(color)));
        for (ink, fill) in shades
            .iter()
            .flat_map(|a| shades.iter().map(move |b| (*a, *b)))
        {
            let read = legible(ink, fill);
            let (a, b) = (luminance(read), luminance(fill));
            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(ratio >= 4.5, "{ink:?} on {fill:?}: {ratio}");
            assert_eq!((read.h, read.s), (ink.h, ink.s));
        }
        // What reads already stays as it is.
        assert_eq!(legible(shades[2], shades[0]), shades[2]);
    }

    #[test]
    fn text_stays_legible_on_every_surface() {
        let ratio = |a: Hsla, b: Hsla| {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        let schemes = [&caelum_core::ANEMO, &caelum_core::VIREO].map(|app| {
            let (on_light, on_dark) = app.accent;
            [(light(on_light), false), (dark(on_dark), true)]
        });
        for (s, dark) in schemes.as_flattened() {
            let p = Palette::of(s, *dark);
            for surface in [p.background, p.sidebar, p.rail, p.field, p.surface] {
                assert!(ratio(p.foreground, surface) >= 4.5, "dark={dark}");
                assert!(ratio(p.muted_foreground, surface) >= 4.5, "dark={dark}");
                assert!(ratio(p.faint, surface) >= 4.5, "dark={dark}");
                // WCAG 2 asks for less of what is not text.
                assert!(ratio(p.border_control, surface) >= 3., "dark={dark}");
            }
            assert!(ratio(p.foreground, p.avatar) >= 4.5, "dark={dark}");
            // Enough addresses for each tint.
            let tints: std::collections::HashSet<_> = (0..200)
                .map(|n| p.person(&format!("@{n}:example.org")))
                .map(|tint| {
                    assert!(ratio(p.foreground, tint) >= 4.5, "dark={dark}");
                    (tint.h * 360.) as u32
                })
                .collect();
            assert_eq!(tints.len(), HUES as usize);
            assert_eq!(p.person("Bo@example.org"), p.person("bo@example.org"));
            for ink in [p.foreground, p.muted_foreground, p.faint] {
                assert!(ratio(ink, p.fill_selected) >= 4.5, "dark={dark}");
            }
            for ink in [p.foreground, p.muted_foreground] {
                assert!(ratio(ink, p.fill_selected_raised) >= 4.5, "dark={dark}");
            }
            // The arrow keys move it, so it has to be seen without a pointer.
            assert!(
                ratio(p.fill_selected_raised, p.elevated) >= 1.3,
                "dark={dark}"
            );
            for fill in [p.primary, p.primary_hover, p.primary_pressed] {
                assert!(ratio(p.primary_foreground, fill) >= 4.5, "dark={dark}");
            }
            assert!(ratio(p.brand, p.background) >= 4.5, "dark={dark}");
        }
    }
}

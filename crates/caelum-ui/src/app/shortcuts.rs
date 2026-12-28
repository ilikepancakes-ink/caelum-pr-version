// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The list of keyboard shortcuts.

use std::time::Duration;

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};

use super::{CaelumApp, ENTER_SENDS, WIDE_LAYOUT};
use crate::icons::Icon;
use crate::layout::Edge as _;
use crate::theme::{Palette, Type as _};
use crate::widgets::icon_button;
use crate::zoom::px;

/// What some keys do.
struct Shortcut {
    /// As the keymap writes them; `secondary` is Command on a Mac and Ctrl
    /// elsewhere.
    keys: &'static str,
    does: &'static str,
}

const fn shortcut(keys: &'static str, does: &'static str) -> Shortcut {
    Shortcut { keys, does }
}

const WINDOW: &[Shortcut] = &[
    shortcut("secondary-k", "Go to a conversation"),
    shortcut("alt-down", "Next conversation"),
    shortcut("alt-up", "Previous conversation"),
    shortcut("secondary-f", "Search the conversation"),
    shortcut("escape", "Close what is open, or go back to writing"),
    shortcut("secondary-=", "Make everything larger"),
    shortcut("secondary--", "Make everything smaller"),
    shortcut("secondary-0", "Back to the normal size"),
    shortcut("secondary-/", "Show these shortcuts"),
    shortcut("secondary-q", "Quit"),
];

const WRITING: &[Shortcut] = &[
    shortcut("enter", "Send"),
    shortcut("shift-enter", "Start a new line"),
    shortcut("up", "Edit your last message, with nothing typed"),
    shortcut("tab", "Pick the person to mention"),
    shortcut("secondary-v", "Paste text, a picture or files"),
];

const PICTURES: &[Shortcut] = &[
    shortcut("left", "Previous picture"),
    shortcut("right", "Next picture"),
    shortcut("+", "Zoom in"),
    shortcut("-", "Zoom out"),
    shortcut("0", "Show the whole picture"),
    shortcut("space", "Play or pause a video"),
    shortcut("m", "Turn its sound off or on"),
];

impl Shortcut {
    fn keystroke(&self, cx: &App) -> Option<Keystroke> {
        Keystroke::parse_with_os(self.keys, cx.platform_info().os).ok()
    }

    /// Whether the keys do anything here: the browser has some of them for
    /// itself.
    fn works(&self, cx: &App) -> bool {
        self.keystroke(cx)
            .is_some_and(|keys| !cx.all_bindings_for_input(&[keys]).is_empty())
    }

    /// The keys to press together, named as on the keyboard.
    fn caps(&self, cx: &App) -> Vec<SharedString> {
        let Some(keystroke) = self.keystroke(cx) else {
            return Vec::new();
        };
        let mac = cx.platform_info().is_mac();
        let held = keystroke.modifiers;
        let mut caps: Vec<SharedString> = [
            (held.control, if mac { "⌃" } else { "Ctrl" }),
            (held.alt, if mac { "⌥" } else { "Alt" }),
            (held.shift, if mac { "⇧" } else { "Shift" }),
            (held.platform, if mac { "⌘" } else { "Super" }),
        ]
        .into_iter()
        .filter(|(held, _)| *held)
        .map(|(_, name)| name.into())
        .collect();
        caps.push(match keystroke.key.as_str() {
            "up" => "↑".into(),
            "down" => "↓".into(),
            "left" => "←".into(),
            "right" => "→".into(),
            "escape" => "Esc".into(),
            "enter" => "Enter".into(),
            "space" => "Space".into(),
            "tab" => "Tab".into(),
            // The plus is on the same key, or on its own.
            "=" => "+".into(),
            "-" => "−".into(),
            key => key.to_uppercase().into(),
        });
        caps
    }
}

/// The shortcuts there are here, under what they are for.
fn groups(cx: &App) -> Vec<(&'static str, Vec<&'static Shortcut>)> {
    let writing = if ENTER_SENDS { WRITING } else { &[] };
    [
        ("Everywhere", WINDOW),
        ("Writing a message", writing),
        ("Looking at a picture", PICTURES),
    ]
    .into_iter()
    .map(|(about, all)| (about, all.iter().filter(|s| s.works(cx)).collect()))
    .filter(|(_, shown): &(_, Vec<_>)| !shown.is_empty())
    .collect()
}

fn row(shortcut: &Shortcut, palette: &Palette, cx: &App) -> gpui::Div {
    let caps = shortcut.caps(cx).into_iter().map(|cap| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .min_w(px(22.))
            .h(px(22.))
            .px(px(6.))
            .rounded(px(5.))
            .border_1()
            .border_color(palette.border_strong)
            .bg(palette.background)
            .t_meta()
            .font_weight(FontWeight::MEDIUM)
            .child(cap)
    });
    div()
        .flex()
        .items_center()
        .gap_3()
        .py_1()
        .t_small()
        .text_color(palette.foreground)
        .child(div().flex_1().min_w_0().child(shortcut.does))
        .child(div().flex().flex_none().gap_1().children(caps))
}

fn group(about: &'static str, all: &[&Shortcut], palette: &Palette, cx: &App) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .pb_1()
                .t_small()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.muted_foreground)
                .child(about),
        )
        .children(all.iter().map(|shortcut| row(shortcut, palette, cx)))
}

impl CaelumApp {
    pub(super) fn show_shortcuts(&mut self, show: bool, cx: &mut Context<Self>) {
        self.shortcuts = show;
        cx.notify();
    }

    pub(super) fn render_shortcuts(
        &self,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.shortcuts;
        let shown =
            crate::motion::presence("shortcuts", open, Duration::from_millis(180), window, cx)?;
        let groups = groups(cx);
        let mut groups = groups
            .iter()
            .map(|(about, all)| group(about, all, palette, cx).flex_1());
        // What is for the whole window beside the rest, where there is room.
        let wide = crate::zoom::viewport_width(window) >= WIDE_LAYOUT;
        let first = groups.next();
        let rest = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap_5()
            .children(groups.map(|group| group.flex_none()));
        let overlay = div()
            .id("shortcuts-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center();
        Some(
            self.hooks
                .pad_dialog(overlay, 16.)
                .bg(gpui::black().opacity(0.5 * shown))
                .when(open, |d| {
                    d.occlude().on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.show_shortcuts(false, cx)),
                    )
                })
                .child(
                    div()
                        .id("shortcuts")
                        .debug_selector(|| "shortcuts".into())
                        .relative()
                        .top(px(8. * (1. - shown)))
                        .opacity(shown)
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(px(if wide { 720. } else { 440. }))
                        .max_h_full()
                        .rounded(px(12.))
                        .bg(palette.surface)
                        .border_1()
                        .border_color(palette.border)
                        .shadow_lg()
                        // Clicks inside the card stay in it.
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .px_5()
                                .py_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .t_title()
                                        .text_color(palette.foreground)
                                        .child("Keyboard shortcuts"),
                                )
                                .child(
                                    icon_button(
                                        "shortcuts-close",
                                        Icon::X,
                                        "Close",
                                        palette,
                                        cx.listener(|this, _, _, cx| {
                                            this.show_shortcuts(false, cx)
                                        }),
                                    )
                                    .icon_at_end(),
                                ),
                        )
                        .child(
                            div()
                                .id("shortcuts-list")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .px_5()
                                .pb_5()
                                .flex()
                                .map(|d| {
                                    if wide {
                                        d.gap_8()
                                    } else {
                                        d.flex_col().gap_5()
                                    }
                                })
                                .children(first)
                                .child(rest),
                        )
                        .children(crate::motion::inert(!open)),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn the_list_shows_keys_that_do_what_it_says(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_base::init(cx);
            crate::app::bind_keys(cx);
            let unbound: Vec<_> = [WINDOW, WRITING, PICTURES]
                .into_iter()
                .flatten()
                .filter(|s| !s.works(cx))
                .map(|s| s.does)
                .collect();
            // Only the desktop's programs bind that one.
            assert_eq!(unbound, ["Quit"]);
            let all: Vec<_> = groups(cx).into_iter().flat_map(|(_, all)| all).collect();
            assert!(all.iter().all(|s| s.does != "Quit"));
            assert_eq!(WRITING[1].caps(cx).last().unwrap(), "Enter");
            assert_eq!(WINDOW[1].caps(cx).last().unwrap(), "↓");
            assert_eq!(WINDOW[5].caps(cx).len(), 2);
        });
    }
}

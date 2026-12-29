// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! How the app looks and what it remembers of the user's picks, kept on this
//! device.

use std::collections::HashMap;

use caelum_core::{AccountCommand, AccountId, Storage, saved};
use gpui::{App, Context};

use super::ChatState;
use crate::i18n::Language;

/// Keeps the emojis picked lately and their skin tone.
pub(super) const EMOJI: &str = "emoji.json";

/// Keeps how the app looks.
pub(super) const DISPLAY: &str = "display.json";

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct EmojiPrefs {
    pub recent: Vec<String>,
    pub tone: Option<u8>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct DisplayPrefs {
    pub compact: bool,
    pub account_colors: HashMap<AccountId, u32>,
    /// The notices of an account's server that the user hid, by event ID,
    /// the last hidden first.
    pub hidden_notices: HashMap<AccountId, Vec<String>>,
    /// How much larger than normal the interface is drawn, if zoomed.
    pub zoom: Option<f32>,
    pub theme: crate::theme::ThemeChoice,
    /// The list shows the picture and the last message of rooms too, and
    /// when it was.
    pub detailed_list: bool,
    /// Times read as 9:51 PM.
    pub twelve_hours: bool,
    /// The interface language's code, as `crate::i18n::Language::code`
    /// names it. English until the user picks another.
    #[serde(default = "default_language")]
    pub language: String,
}

fn default_language() -> String {
    Language::En.code().to_owned()
}

impl Default for DisplayPrefs {
    fn default() -> Self {
        Self {
            compact: false,
            account_colors: HashMap::new(),
            hidden_notices: HashMap::new(),
            zoom: None,
            theme: Default::default(),
            detailed_list: false,
            twelve_hours: false,
            language: default_language(),
        }
    }
}

/// What the app itself keeps on this device, besides its accounts.
pub(super) struct Kept {
    pub drafts: crate::drafts::Drafts,
    pub emoji_prefs: EmojiPrefs,
    pub display: DisplayPrefs,
}

impl Kept {
    /// Reads it, and has the app look as it says.
    pub(super) fn load(storage: &Storage, cx: &mut App) -> Self {
        let display: DisplayPrefs = saved::load(&storage.root().join(DISPLAY)).unwrap_or_default();
        if let Some(factor) = display.zoom {
            crate::zoom::set_factor(factor);
        }
        crate::times::set_twelve_hours(display.twelve_hours);
        crate::i18n::set_language(Language::from_code(&display.language));
        if display.theme != Default::default() {
            crate::theme::choose(display.theme, cx);
        }
        Self {
            drafts: crate::drafts::Drafts::load(storage.root().join("drafts.json")),
            emoji_prefs: saved::load(&storage.root().join(EMOJI)).unwrap_or_default(),
            display,
        }
    }
}

impl ChatState {
    pub(crate) fn compact(&self) -> bool {
        self.display.compact
    }

    pub(crate) fn toggle_compact(&mut self, cx: &mut Context<Self>) {
        self.display.compact = !self.display.compact;
        self.save_display();
        cx.notify();
    }

    pub(crate) fn detailed_list(&self) -> bool {
        self.display.detailed_list
    }

    pub(crate) fn set_detailed_list(&mut self, on: bool, cx: &mut Context<Self>) {
        self.display.detailed_list = on;
        self.save_display();
        cx.notify();
    }

    pub(crate) fn twelve_hours(&self) -> bool {
        self.display.twelve_hours
    }

    pub(crate) fn set_twelve_hours(&mut self, on: bool, cx: &mut Context<Self>) {
        self.display.twelve_hours = on;
        self.save_display();
        crate::times::set_twelve_hours(on);
        cx.notify();
    }

    /// The interface language the user picked.
    pub(crate) fn language(&self) -> Language {
        Language::from_code(&self.display.language)
    }

    pub(crate) fn set_language(&mut self, language: Language, cx: &mut Context<Self>) {
        self.display.language = language.code().to_owned();
        self.save_display();
        crate::i18n::set_language(language);
        cx.notify();
    }

    pub(crate) fn theme(&self) -> crate::theme::ThemeChoice {
        self.display.theme
    }

    pub(crate) fn set_theme(&mut self, choice: crate::theme::ThemeChoice, cx: &mut Context<Self>) {
        self.display.theme = choice;
        self.save_display();
        crate::theme::choose(choice, cx);
        cx.notify();
    }

    /// Keeps the zoom factor for the next start.
    pub(crate) fn save_zoom(&mut self, factor: f32) {
        self.display.zoom = (factor != 1.).then_some(factor);
        self.save_display();
    }

    pub(crate) fn account_color(&self, id: &AccountId) -> Option<u32> {
        self.display.account_colors.get(id).copied()
    }

    pub(crate) fn set_account_color(
        &mut self,
        id: AccountId,
        color: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        if let Some(color) = color {
            self.display.account_colors.insert(id, color);
        } else {
            self.display.account_colors.remove(&id);
        }
        self.save_display();
        cx.notify();
    }

    pub(super) fn save_display(&self) {
        self.save_prefs(DISPLAY, &self.display);
    }

    /// The emojis the user picked lately, most recent first: those the
    /// account knows of, then others picked on this device.
    pub fn recent_emoji(&self) -> Vec<String> {
        let shared = self.active().map_or(&[][..], |a| &a.recent_emoji);
        let here = self.emoji_prefs.recent.iter();
        let here = here.filter(|emoji| !shared.contains(emoji));
        shared.iter().chain(here).cloned().collect()
    }

    /// The skin tone the user picked for emojis that have them, if any:
    /// 1 (light) to 5 (dark).
    pub fn skin_tone(&self) -> Option<u8> {
        self.emoji_prefs.tone
    }

    pub fn set_skin_tone(&mut self, tone: Option<u8>, cx: &mut Context<Self>) {
        self.emoji_prefs.tone = tone;
        self.save_emoji_prefs();
        cx.notify();
    }

    /// Puts `emoji` first among the recent ones.
    pub fn used_emoji(&mut self, emoji: &str) {
        const KEPT: usize = 24;
        let recent = &mut self.emoji_prefs.recent;
        recent.retain(|e| e != emoji);
        recent.insert(0, emoji.to_owned());
        recent.truncate(KEPT);
        self.save_emoji_prefs();
        let active = self.active_account.clone();
        if let Some(account) = active.and_then(|id| self.account_mut(&id))
            && account.protocol.capabilities().shares_recent_emoji
        {
            // The account's list says the same once it synced.
            account.recent_emoji.retain(|e| e != emoji);
            account.recent_emoji.insert(0, emoji.to_owned());
            account.send(AccountCommand::UsedEmoji(emoji.to_owned()));
        }
    }

    fn save_emoji_prefs(&self) {
        self.save_prefs(EMOJI, &self.emoji_prefs);
    }

    fn save_prefs(&self, name: &str, prefs: &impl serde::Serialize) {
        let path = self.storage.root().join(name);
        if let Err(e) = saved::save(&path, prefs) {
            log::warn!("could not save {}: {e}", path.display());
        }
    }
}

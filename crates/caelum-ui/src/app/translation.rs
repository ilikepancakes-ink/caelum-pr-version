// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Messages in the user's language, under the ones they come from. They are
//! translated on this device (see `caelum_translate`); a browser cannot.

use caelum_core::Message;
use gpui::{Context, InteractiveElement as _, ParentElement as _, Styled as _, div};

use super::CaelumApp;
#[cfg(not(target_family = "wasm"))]
use crate::i18n::{Language, language};
use crate::i18n::{t, tr};
use crate::icons::{Icon, icon};
use crate::theme::{Palette, Type as _};
use crate::widgets::Button;

/// A translation the user asked for.
pub(super) struct Asked {
    /// What the message said. Once it is edited, this is of something else.
    of: String,
    state: State,
}

#[cfg_attr(target_family = "wasm", expect(dead_code))]
enum State {
    Translating,
    /// This many megabytes come first.
    Downloading(u64),
    Done {
        text: String,
        /// The language it was in, by its tag.
        source: String,
    },
}

/// Whether messages can be translated here.
pub(super) const AVAILABLE: bool = cfg!(not(target_family = "wasm"));

impl CaelumApp {
    /// Translates a message into the language of the app and shows that under
    /// it, or says why not.
    #[cfg(not(target_family = "wasm"))]
    pub(super) fn translate_message(&mut self, message: &Message, cx: &mut Context<Self>) {
        use caelum_translate::{Problem, Translation, translate};

        enum Progress {
            Downloading(u64),
            Ended(Result<Translation, Problem>),
        }

        let (id, text) = (message.id.clone(), message.body.clone());
        let asked = Asked {
            of: text.clone(),
            state: State::Translating,
        };
        self.translations.insert(id.clone(), asked);
        self.messages.remeasure(|m| m.id == id);
        cx.notify();

        let chat = self.chat.read(cx);
        let target = chat.language().code();
        let folder = chat.storage().root().join("translation");
        let (tx, rx) = async_channel::unbounded();
        chat.runtime().spawn(async move {
            let told = tx.clone();
            let downloading = move |megabytes| {
                let _ = told.try_send(Progress::Downloading(megabytes));
            };
            let ended = translate(text, target, &folder, downloading).await;
            let _ = tx.try_send(Progress::Ended(ended));
        });
        cx.spawn(async move |this, cx| {
            while let Ok(progress) = rx.recv().await {
                let shown = this.update(cx, |this, cx| {
                    let state = match progress {
                        Progress::Downloading(megabytes) => State::Downloading(megabytes),
                        Progress::Ended(Ok(Translation { text, source })) => {
                            State::Done { text, source }
                        }
                        Progress::Ended(Err(problem)) => {
                            // Without it, the user has dismissed the translation.
                            if this.translations.remove(&id).is_some() {
                                let why = why_not(&problem);
                                this.chat.update(cx, |chat, cx| {
                                    chat.error = Some(why);
                                    cx.notify();
                                });
                            }
                            this.messages.remeasure(|m| m.id == id);
                            cx.notify();
                            return;
                        }
                    };
                    if let Some(asked) = this.translations.get_mut(&id) {
                        asked.state = state;
                        this.messages.remeasure(|m| m.id == id);
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    #[cfg(target_family = "wasm")]
    pub(super) fn translate_message(&mut self, _message: &Message, _cx: &mut Context<Self>) {}

    /// The translation of a message, if the user asked for one.
    pub(super) fn render_translation(
        &self,
        message: &Message,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let asked = self.translations.get(&message.id)?;
        if asked.of != message.body {
            return None;
        }
        let (text, about) = match &asked.state {
            State::Translating => (None, t("translating").to_owned()),
            State::Downloading(megabytes) => {
                (None, tr!("translation-downloading", megabytes = *megabytes))
            }
            State::Done { text, source } => (
                Some(text.clone()),
                tr!("translation-from", language = language_name(source)),
            ),
        };
        let muted = palette.muted_foreground;
        let id = message.id.clone();
        let dismiss = Button::new(gpui::ElementId::Name(
            format!("dismiss-translation-{id}").into(),
        ))
        .debug_selector(|| "dismiss-translation".to_owned())
        .cursor_pointer()
        .text_color(palette.brand)
        .child(t("translation-hide"))
        .accessibility_label(t("translation-hide-label"))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.translations.remove(&id);
            this.messages.remeasure(|m| m.id == id);
            cx.notify();
        }));
        Some(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .mt_1()
                .pl_2()
                .border_l_2()
                .border_color(palette.border)
                .debug_selector(|| "translation".to_owned())
                .children(text.map(|text| div().min_w_0().t_body().child(text)))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x_2()
                        .t_small()
                        .text_color(muted)
                        .child(icon(Icon::Globe, 12., muted).flex_none())
                        .child(about)
                        .child(dismiss),
                ),
        )
    }
}

/// What the user is told when there is no translation.
#[cfg(not(target_family = "wasm"))]
fn why_not(problem: &caelum_translate::Problem) -> String {
    use caelum_translate::Problem;
    match problem {
        Problem::UnknownLanguage => t("translation-unknown"),
        Problem::SameLanguage => t("translation-same"),
        Problem::NoModel => t("translation-none"),
        Problem::Download => t("translation-download-failed"),
        Problem::Failed => t("translation-failed"),
    }
    .to_owned()
}

/// What a language is called, in itself unless the app is in English.
#[cfg(not(target_family = "wasm"))]
fn language_name(tag: &str) -> String {
    match caelum_translate::language_name(tag) {
        Some((english, _)) if language() == Language::En => english.to_owned(),
        Some((_, native)) => native.to_owned(),
        None => tag.to_owned(),
    }
}

#[cfg(target_family = "wasm")]
fn language_name(tag: &str) -> String {
    tag.to_owned()
}

#[cfg(test)]
impl CaelumApp {
    /// As if `text` had been translated.
    pub(super) fn show_translation(&mut self, id: &str, of: &str, text: &str) {
        let state = State::Done {
            text: text.to_owned(),
            source: "de".to_owned(),
        };
        let of = of.to_owned();
        self.translations.insert(id.to_owned(), Asked { of, state });
    }
}

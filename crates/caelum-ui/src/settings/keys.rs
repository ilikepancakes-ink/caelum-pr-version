// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The file of message keys, saved and read.

use std::path::PathBuf;

use gpui::IntoElement as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{Context, ParentElement as _, Styled as _, Window, div};

use super::{SettingsPanel, answers};
use crate::state::{Account, KeyFile};
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, button, text_field};

/// What the user is about to do with a file of message keys.
#[derive(Clone, PartialEq)]
pub(super) enum KeyTransfer {
    Export,
    /// Read the file at this path.
    Import(PathBuf),
}

/// What the file of message keys is called, unless the user says otherwise.
fn key_file() -> String {
    format!("{}-keys.txt", caelum_core::app().slug)
}

impl SettingsPanel {
    /// Types a passphrase for a file of message keys, twice, and saves it.
    #[cfg(test)]
    pub fn try_export(
        &mut self,
        first: &str,
        again: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_key_passphrase(KeyTransfer::Export, window, cx);
        for (input, text) in [(&self.key_passphrase, first), (&self.key_repeat, again)] {
            input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        }
        self.transfer_keys(cx);
    }

    /// Asks for the passphrase of a file of message keys to save or read.
    fn ask_key_passphrase(
        &mut self,
        transfer: KeyTransfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keys = Some(transfer);
        self.key_problem = None;
        if let Some(id) = self.open.clone() {
            self.chat
                .update(cx, |chat, _| chat.clear_account_results(&id));
        }
        for input in [&self.key_repeat, &self.key_passphrase] {
            input.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// Lets the user pick the file of message keys to read.
    fn pick_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.open.clone();
        let picked = crate::pick_file(&self.hooks, "Import", cx);
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| match picked {
                Ok(Some(path)) if this.open == account => {
                    this.ask_key_passphrase(KeyTransfer::Import(path), window, cx)
                }
                Ok(_) => {}
                Err(e) => this.chat.update(cx, |chat, cx| {
                    chat.error = Some(format!("Could not open the file: {e:#}"));
                    cx.notify();
                }),
            });
        })
        .detach();
    }

    /// Saves or reads the message keys with the passphrase typed.
    pub(super) fn transfer_keys(&mut self, cx: &mut Context<Self>) {
        let (Some(account), Some(transfer)) = (self.open.clone(), self.keys.clone()) else {
            return;
        };
        let passphrase = self.key_passphrase.read(cx).value().to_string();
        let export = transfer == KeyTransfer::Export;
        self.key_problem = if passphrase.is_empty() {
            Some("Enter the file's passphrase.")
        } else if export && passphrase.chars().count() < 8 {
            Some("Choose a passphrase of at least 8 characters.")
        } else if export && passphrase != *self.key_repeat.read(cx).value() {
            Some("The passphrases do not match.")
        } else {
            None
        };
        cx.notify();
        if self.key_problem.is_some() {
            return;
        }
        let path = match transfer {
            KeyTransfer::Import(path) => path,
            // Goes to the downloads once it is written.
            KeyTransfer::Export if self.hooks.save_download.is_some() => {
                match self.chat.read(cx).staging_path() {
                    Ok(path) => path,
                    Err(e) => {
                        self.chat.update(cx, |chat, cx| {
                            chat.error = Some(format!("Could not save the file: {e}"));
                            cx.notify();
                        });
                        return;
                    }
                }
            }
            KeyTransfer::Export => {
                let picked =
                    cx.prompt_for_new_path(&crate::downloads_directory(), Some(&key_file()));
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(path))) = picked.await {
                        let _ = this.update(cx, |this, cx| {
                            this.keys = None;
                            this.chat.update(cx, |chat, cx| {
                                chat.transfer_keys(&account, true, path, passphrase);
                                cx.notify();
                            });
                        });
                    }
                })
                .detach();
                return;
            }
        };
        self.keys = None;
        self.chat.update(cx, |chat, cx| {
            chat.transfer_keys(&account, export, path, passphrase);
            cx.notify();
        });
    }

    /// Moves a file of message keys just written to the user's downloads,
    /// where the platform keeps those apart.
    pub(super) fn publish_keys(&mut self, cx: &mut Context<Self>) {
        let Some(publish) = self.hooks.save_download.clone() else {
            return;
        };
        let written = self.chat.update(cx, |chat, _| {
            chat.accounts.iter_mut().find_map(|account| {
                match account
                    .crypto
                    .key_file
                    .take_if(|f| matches!(f, KeyFile::Exported(Ok(_))))
                {
                    Some(KeyFile::Exported(Ok(path))) => Some(path),
                    _ => None,
                }
            })
        });
        let Some(path) = written else { return };
        let published = cx.background_executor().spawn(async move {
            let result = publish(&path, &key_file());
            let _ = caelum_core::fs::remove_file(&path);
            result
        });
        cx.spawn(async move |this, cx| {
            let result = published.await;
            let _ = this.update(cx, |this, cx| {
                this.chat.update(cx, |chat, cx| match result {
                    Ok(place) => chat.set_notice(format!("Saved {} to {place}", key_file()), cx),
                    Err(e) => {
                        chat.error = Some(format!("Could not save the file: {e}"));
                        cx.notify();
                    }
                })
            });
        })
        .detach();
    }

    /// Staying connected while the app is closed, for every account on the
    /// device.
    /// Saving the keys of encrypted messages to a file, and reading one.
    pub(super) fn render_keys(
        &self,
        account: &Account,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let muted = palette.muted_foreground;
        let mut column = div().flex().flex_col().gap_3();
        let text = match &self.keys {
            None => {
                "A file with the keys of your encrypted messages lets another device or app \
                 read them, also without recovery."
            }
            Some(KeyTransfer::Export) => {
                "Choose a passphrase to protect the file. Whoever has both can read your \
                 encrypted messages up to now."
            }
            Some(KeyTransfer::Import(_)) => "Enter the passphrase the file was saved with.",
        };
        column = column.child(div().t_small().text_color(muted).child(text));
        let working = account.crypto.key_file == Some(KeyFile::Working);
        let Some(transfer) = &self.keys else {
            let outcome = match &account.crypto.key_file {
                Some(KeyFile::Working) => Some(("One moment…".to_owned(), muted)),
                Some(KeyFile::Exported(Ok(path))) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    Some((format!("Your keys are in {name}."), palette.brand))
                }
                Some(KeyFile::Imported(Ok(0))) => Some((
                    "You had all the keys of that file.".to_owned(),
                    palette.brand,
                )),
                Some(KeyFile::Imported(Ok(1))) => {
                    Some(("Read 1 new key.".to_owned(), palette.brand))
                }
                Some(KeyFile::Imported(Ok(new))) => {
                    Some((format!("Read {new} new keys."), palette.brand))
                }
                Some(KeyFile::Exported(Err(e)) | KeyFile::Imported(Err(e))) => {
                    Some((e.clone(), palette.destructive))
                }
                None => None,
            };
            if let Some((text, color)) = outcome {
                column = column.child(div().t_small().text_color(color).child(text));
            }
            return column.when(!working, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(button(
                            "keys-export",
                            "Export keys",
                            ButtonKind::Secondary,
                            palette,
                            cx.listener(|this, _, window, cx| {
                                this.ask_key_passphrase(KeyTransfer::Export, window, cx)
                            }),
                        ))
                        .child(button(
                            "keys-import",
                            "Import keys",
                            ButtonKind::Secondary,
                            palette,
                            cx.listener(|this, _, window, cx| this.pick_keys(window, cx)),
                        )),
                )
            });
        };
        let export = *transfer == KeyTransfer::Export;
        column = column.child(text_field(
            "keys-passphrase",
            "Passphrase",
            &self.key_passphrase,
            palette,
            window,
            cx,
        ));
        if export {
            column = column.child(text_field(
                "keys-repeat",
                "Passphrase again",
                &self.key_repeat,
                palette,
                window,
                cx,
            ));
        }
        if let Some(problem) = self.key_problem {
            column = column.child(
                div()
                    .t_small()
                    .text_color(palette.destructive)
                    .child(problem),
            );
        }
        column.child(answers(vec![
            button(
                "keys-cancel",
                "Cancel",
                ButtonKind::Outline,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.keys = None;
                    cx.notify();
                }),
            )
            .into_any_element(),
            button(
                "keys-go",
                if export { "Save file" } else { "Import" },
                ButtonKind::Primary,
                palette,
                cx.listener(|this, _, _, cx| this.transfer_keys(cx)),
            )
            .into_any_element(),
        ]))
    }
}

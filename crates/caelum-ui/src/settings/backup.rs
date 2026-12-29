// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Backups of the accounts and settings on this device (see
//! [`caelum_core::backup`]).

use caelum_core::Protocol;
use gpui::{Context, Entity, ParentElement as _, Styled as _, Window, div};

use super::SettingsPanel;
use crate::PlatformHooks;
use crate::i18n::t;
use crate::state::ChatState;
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, button, text_field};

/// Restores a backup the user picks. Gives what to tell them, and whether
/// that is a problem, unless they pick none.
pub(crate) fn pick_backup<T: 'static>(
    hooks: &PlatformHooks,
    chat: Entity<ChatState>,
    passphrase: String,
    window: &Window,
    cx: &mut Context<T>,
) -> gpui::Task<Option<(String, bool)>> {
    if passphrase.is_empty() {
        let missing = "Enter the passphrase of the backup first.";
        return gpui::Task::ready(Some((missing.to_owned(), true)));
    }
    let picked = crate::pick_file(hooks, t("backup-restore"), cx);
    window.spawn(cx, async move |cx| {
        let file = match picked.await {
            Ok(path) => caelum_core::fs::read(path?),
            Err(e) => return Some((format!("Could not open the file: {e:#}"), true)),
        };
        let file = match file {
            Ok(file) => file,
            Err(e) => return Some((format!("Could not open the file: {e}"), true)),
        };
        let restored = chat.update(cx, |chat, cx| chat.restore_backup(&file, &passphrase, cx));
        Some(match restored {
            Ok(said) => (said, false),
            Err(e) => (format!("{e:#}"), true),
        })
    })
}

impl SettingsPanel {
    /// A backup of the accounts and settings on this device, sealed with a
    /// passphrase, and restoring one.
    pub(super) fn render_backup(
        &self,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let mut column = div().flex().flex_col().gap_3().child(
            div().t_small().text_color(palette.muted_foreground).child(
                match caelum_core::app().protocol {
                    Protocol::Matrix => t("backup-about-matrix"),
                    Protocol::Xmpp => t("backup-about-xmpp"),
                },
            ),
        );
        column = column.child(text_field(
            "backup-passphrase",
            t("backup-passphrase"),
            &self.backup_passphrase,
            palette,
            window,
            cx,
        ));
        if let Some((text, wrong)) = &self.backup_result {
            let color = if *wrong {
                palette.destructive
            } else {
                palette.brand
            };
            column = column.child(div().t_small().text_color(color).child(text.clone()));
        }
        column.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(button(
                    "backup-export",
                    t("backup-export"),
                    ButtonKind::Secondary,
                    palette,
                    cx.listener(|this, _, _, cx| this.export_backup(cx)),
                ))
                .child(button(
                    "backup-import",
                    t("backup-restore"),
                    ButtonKind::Outline,
                    palette,
                    cx.listener(|this, _, window, cx| this.import_backup(window, cx)),
                )),
        )
    }

    fn export_backup(&mut self, cx: &mut Context<Self>) {
        let passphrase = self.backup_passphrase.read(cx).value().to_string();
        let storage = self.chat.read(cx).storage().clone();
        let file = match caelum_core::backup::export(&storage, &passphrase) {
            Ok(file) => file,
            Err(e) => {
                self.backup_result = Some((format!("{e:#}"), true));
                cx.notify();
                return;
            }
        };
        let name = caelum_core::backup::suggested_name();
        if let Some(publish) = self.hooks.save_download.clone() {
            let staging = match self.chat.read(cx).staging_path() {
                Ok(path) => path,
                Err(e) => {
                    self.backup_result = Some((format!("Could not save the file: {e}"), true));
                    cx.notify();
                    return;
                }
            };
            let written = caelum_core::fs::write(&staging, &file);
            if let Err(e) = written {
                self.backup_result = Some((format!("Could not save the file: {e}"), true));
                cx.notify();
                return;
            }
            let published = cx.background_executor().spawn(async move {
                let result = publish(&staging, &name);
                let _ = caelum_core::fs::remove_file(&staging);
                result
            });
            cx.spawn(async move |this, cx| {
                let result = published.await;
                let _ = this.update(cx, |this, cx| {
                    this.backup_result = Some(match result {
                        Ok(place) => (format!("Backup saved to {place}."), false),
                        Err(e) => (format!("Could not save the file: {e}"), true),
                    });
                    cx.notify();
                });
            })
            .detach();
        } else {
            let picked = cx.prompt_for_new_path(&crate::downloads_directory(), Some(&name));
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(path))) = picked.await {
                    let result = caelum_core::fs::write(&path, &file);
                    let _ = this.update(cx, |this, cx| {
                        this.backup_result = Some(match result {
                            Ok(()) => (format!("Backup saved to {}.", path.display()), false),
                            Err(e) => (format!("Could not save the file: {e}"), true),
                        });
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn import_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let passphrase = self.backup_passphrase.read(cx).value().to_string();
        let restored = pick_backup(&self.hooks, self.chat.clone(), passphrase, window, cx);
        cx.spawn(async move |this, cx| {
            if let Some(result) = restored.await {
                let _ = this.update(cx, |this, cx| {
                    this.backup_result = Some(result);
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

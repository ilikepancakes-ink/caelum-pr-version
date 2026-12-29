// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Making and changing packs of custom emoji and stickers, in place of what
//! the emoji picker lists.

use std::path::PathBuf;

use caelum_core::{ImagePack, PackChange, PackImage, PackPicture, PackUsage};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_base::input::InputState;

use super::setup::{new_field, on_enter};
use super::{CaelumApp, choice_chip};
use crate::icons::{Icon, icon};
use crate::ime::Field;
use crate::layout::chip_row;
use crate::theme::{Palette, Type as _};
use crate::widgets::{
    ButtonKind, bare_text_field, button, icon_button_in, target_size, text_field_with,
};
use crate::zoom::px;

/// Side of a pack's picture in the editor.
const PICTURE: f32 = 32.;

/// A pack being made or changed.
pub(super) struct PackEditor {
    /// The id of the pack, or `None` for a new one.
    pub pack: Option<String>,
    pub name: Entity<InputState>,
    /// It was opened from the emoji tab: its pictures are emoji, named
    /// one by one and searched by those names, rather than stickers.
    pub emoji: bool,
    /// The name for the next picture added, if the user gives one.
    pub picture_name: Entity<InputState>,
    /// A new pack being made, by its name and the packs there were
    /// before it, so the editor can stay with it once it arrives and
    /// more emoji can be added to it.
    awaiting: Option<(String, Vec<String>)>,
    /// The picture being renamed, by its shortcode, and its new one.
    pub renaming: Option<(String, Entity<InputState>)>,
    /// It asks to confirm removing the pack.
    confirming: bool,
    _name_entered: Subscription,
    rename_entered: Option<Subscription>,
}

impl CaelumApp {
    /// Opens the editor for a pack, or for a new one.
    pub(super) fn edit_pack(
        &mut self,
        pack: Option<&ImagePack>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let emoji = !self.picker.stickers;
        let name = new_field(
            if emoji {
                "Name of the emoji pack"
            } else {
                "Name of the pack"
            },
            Field::Prose,
            &self.hooks,
            window,
            cx,
        );
        let picture_name = new_field(
            if emoji {
                "Name of the emoji"
            } else {
                "Name of the picture"
            },
            Field::Prose,
            &self.hooks,
            window,
            cx,
        );
        name.update(cx, |field, cx| {
            if let Some(pack) = pack {
                field.set_value(pack.name.clone(), window, cx);
            } else if !cfg!(target_os = "android") {
                // On a phone the keyboard would cover the pack being made,
                // and a field focused before it is shown cannot be tapped
                // to bring the keyboard back: it is focused already, so
                // nothing asks for the keyboard again. Tapping the field
                // focuses it then, as with the picker's search.
                field.focus(window, cx);
            }
        });
        self.picker.editor = Some(PackEditor {
            pack: pack.map(|pack| pack.id.clone()),
            renaming: None,
            confirming: false,
            _name_entered: on_enter(
                &name,
                |this, window, cx| this.name_pack(window, cx),
                window,
                cx,
            ),
            rename_entered: None,
            name,
            emoji,
            picture_name,
            awaiting: None,
        });
        cx.notify();
    }

    pub(super) fn close_pack_editor(&mut self, cx: &mut Context<Self>) {
        self.picker.editor = None;
        cx.notify();
    }

    /// Stays with the pack being changed as the packs changed, and leaves
    /// it when it is gone.
    pub(super) fn follow_edited_pack(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.picker.editor else {
            return;
        };
        if editor.pack.is_none() {
            // The pack just made has arrived: stay with it, so the next
            // emoji goes into it too.
            if let Some((name, known)) = &editor.awaiting
                && let Some(pack) = self
                    .picker
                    .packs
                    .iter()
                    .find(|pack| pack.name == *name && !known.contains(&pack.id))
            {
                editor.pack = Some(pack.id.clone());
                editor.awaiting = None;
            }
            return;
        }
        let Some(id) = &mut editor.pack else {
            return;
        };
        *id = self.chat.read(cx).current_pack(id).to_owned();
        if !self.picker.packs.iter().any(|pack| pack.id == *id) {
            self.picker.editor = None;
        }
    }

    /// The pack the editor changes.
    fn edited_pack(&self) -> Option<&ImagePack> {
        let id = self.picker.editor.as_ref()?.pack.as_ref()?;
        self.picker.packs.iter().find(|pack| pack.id == *id)
    }

    fn change_edited_pack(&mut self, change: PackChange, cx: &mut Context<Self>) {
        if let Some(id) = self.edited_pack().map(|pack| pack.id.clone()) {
            self.chat.update(cx, |chat, _| chat.change_pack(id, change));
        }
        cx.notify();
    }

    /// The name typed for the pack, when it has one it did not have.
    fn new_pack_name(&self, cx: &gpui::App) -> Option<String> {
        let editor = self.picker.editor.as_ref()?;
        let name = editor.name.read(cx).value().trim().to_owned();
        let known = self.edited_pack().map(|pack| pack.name.as_str());
        (!name.is_empty() && known != Some(name.as_str())).then_some(name)
    }

    /// Gives the pack the name typed. A new one goes on to its first
    /// picture, as there is no pack without any.
    fn name_pack(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.new_pack_name(cx) else {
            return;
        };
        if self.edited_pack().is_some() {
            self.change_edited_pack(PackChange::Rename(name), cx);
        } else {
            self.pick_pack_picture(window, cx);
        }
    }

    /// Lets the user pick a picture to add to the pack, or to make a new
    /// pack of, under the name typed for it if there is one.
    fn pick_pack_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pack = self.edited_pack().map(|pack| pack.id.clone());
        let name = self.new_pack_name(cx);
        let Some(editor) = &self.picker.editor else {
            return;
        };
        if editor.awaiting.is_some() {
            return;
        }
        let emoji = editor.emoji;
        let field = editor.picture_name.clone();
        let picture_name = field.read(cx).value().trim().to_owned();
        self.pick_for_pack("Add", window, cx, move |this, path, window, cx| {
            // The editor may have closed meanwhile, or gone on with a pack
            // made of another picture.
            let still = this
                .picker
                .editor
                .as_ref()
                .filter(|editor| editor.picture_name == field);
            if still.is_some_and(|editor| editor.awaiting.is_some()) {
                return this.chat.update(cx, |chat, cx| {
                    chat.error = Some(
                        "The pack is still being made. Add the picture once it is there.".into(),
                    );
                    cx.notify();
                });
            }
            let made = still.and(this.edited_pack()).map(|pack| pack.id.clone());
            let change = made.or(pack);
            // Ready for the next one's name.
            field.update(cx, |field, cx| {
                if field.value().trim() == picture_name {
                    field.set_value("", window, cx);
                }
            });
            let picture = PackPicture::named(path, Some(picture_name));
            match (change, name) {
                (Some(pack), _) => this.chat.update(cx, |chat, cx| {
                    chat.change_pack(pack, PackChange::AddPictures(vec![picture]));
                    chat.set_notice(
                        if emoji {
                            "Adding the emoji…".into()
                        } else {
                            "Adding the picture…".into()
                        },
                        cx,
                    );
                }),
                (None, Some(name)) => {
                    // Stay open: once the new pack arrives the editor follows
                    // it, and more emoji can be named and added to it.
                    let known = this.picker.packs.iter().map(|p| p.id.clone()).collect();
                    if let Some(editor) = &mut this.picker.editor
                        && editor.picture_name == field
                    {
                        editor.awaiting = Some((name.clone(), known));
                    }
                    // From the emoji tab it is a pack of emoji; from the
                    // stickers tab, of both. On XMPP either is both, as its
                    // packs cannot say.
                    let usage = if emoji {
                        PackUsage::Emoji
                    } else {
                        PackUsage::Both
                    };
                    this.chat.update(cx, |chat, cx| {
                        chat.create_pack(name, vec![picture], usage);
                        chat.set_notice("Making the pack…".into(), cx);
                    });
                }
                (None, None) => {}
            }
            cx.notify();
        });
    }

    /// A change to a pack failed: the one being made may never come, so the
    /// editor lets the user try again.
    pub(super) fn pack_failed(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.picker.editor {
            editor.awaiting = None;
            cx.notify();
        }
    }

    /// Lets the user pick what the pack itself shows as.
    fn pick_pack_avatar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pack) = self.edited_pack().map(|pack| pack.id.clone()) else {
            return;
        };
        self.pick_for_pack("Use as picture", window, cx, move |this, path, _, cx| {
            this.chat.update(cx, |chat, cx| {
                chat.change_pack(pack, PackChange::SetAvatar(Some(path)));
                chat.set_notice("Changing the picture…".into(), cx);
            });
        });
    }

    /// Has the user pick a file, for `picked` unless they went elsewhere
    /// meanwhile.
    fn pick_for_pack(
        &mut self,
        verb: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let chat = self.chat.read(cx);
        let open = (
            chat.active_account.clone(),
            chat.active_conversation.clone(),
        );
        let picked = crate::pick_file(&self.hooks, verb, cx);
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let path = match picked {
                    Ok(Some(path)) => path,
                    Ok(None) => return,
                    Err(e) => {
                        return this.chat.update(cx, |chat, cx| {
                            chat.error = Some(format!("Could not open the file: {e:#}"));
                            cx.notify();
                        });
                    }
                };
                let chat = this.chat.read(cx);
                let now = (&chat.active_account, &chat.active_conversation);
                if now == (&open.0, &open.1) {
                    done(this, path, window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn start_renaming_picture(
        &mut self,
        shortcode: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = new_field("", Field::Prose, &self.hooks, window, cx);
        field.update(cx, |field, cx| {
            field.set_value(shortcode.clone(), window, cx);
            field.focus(window, cx);
        });
        let entered = on_enter(&field, |this, _, cx| this.rename_picture(cx), window, cx);
        if let Some(editor) = &mut self.picker.editor {
            editor.renaming = Some((shortcode, field));
            editor.rename_entered = Some(entered);
        }
        cx.notify();
    }

    /// Gives a picture of the pack the name typed.
    pub(super) fn rename_picture(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.picker.editor else {
            return;
        };
        let Some((shortcode, field)) = editor.renaming.take() else {
            return;
        };
        editor.rename_entered = None;
        let to = field.read(cx).value().trim().to_owned();
        if !to.is_empty() && to != shortcode {
            self.change_edited_pack(PackChange::RenamePicture { shortcode, to }, cx);
        }
        cx.notify();
    }

    /// The editor, where the picker lists emoji or stickers otherwise.
    pub(super) fn render_pack_editor(
        &self,
        editor: &PackEditor,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let pack = self.edited_pack();
        let arranges = self.chat.read(cx).capabilities().own_stickers;
        let can_name = self.new_pack_name(cx).is_some();
        let awaiting = editor.awaiting.is_some();
        let save = (pack.is_some() && can_name).then(|| {
            icon_button_in(
                "pack-rename",
                Icon::Check,
                16.,
                palette.primary,
                "Save name",
                palette,
                cx.listener(|this, _, window, cx| this.name_pack(window, cx)),
            )
            .into_any_element()
        });
        let head = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                icon_button_in(
                    "pack-back",
                    Icon::ArrowLeft,
                    18.,
                    palette.muted_foreground,
                    "Back",
                    palette,
                    cx.listener(|this, _, _, cx| this.close_pack_editor(cx)),
                )
                .size(target_size(36.))
                .rounded(px(10.)),
            )
            .child(
                div()
                    .flex_1()
                    .t_name()
                    .text_color(palette.foreground)
                    .child(match (pack.is_some(), editor.emoji) {
                        (true, true) => "Change emoji pack",
                        (true, false) => "Change pack",
                        (false, true) => "New emoji pack",
                        (false, false) => "New pack",
                    }),
            )
            .child(
                icon_button_in(
                    "pack-close",
                    Icon::X,
                    16.,
                    palette.muted_foreground,
                    "Close",
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.open.emoji = None;
                        cx.notify();
                    }),
                )
                .size(target_size(36.))
                .rounded(px(10.)),
            );
        let hint = (pack.is_none()).then(|| {
            div()
                .t_small()
                .text_color(palette.muted_foreground)
                .child(if editor.emoji {
                    "Name the pack, name the emoji, then pick its picture. The name is \
                     what you search for in the emoji tab and type between colons, as \
                     :cat_wave:. Add as many as you like."
                } else if arranges {
                    "Name the pack, then pick the first picture for it. You can add more \
                     after, and use them as emoji in text or send them as stickers."
                } else {
                    "Name the pack, then pick the first picture for it. You can add more after. \
                     Everyone in this room can use them."
                })
        });
        let pictures = pack.into_iter().flat_map(|pack| {
            pack.images
                .iter()
                .enumerate()
                .map(|(ix, image)| self.render_pack_picture(editor, ix, image, palette, window, cx))
        });
        let add = button(
            "pack-add",
            match (pack.is_some(), editor.emoji) {
                _ if awaiting => "Making the pack…",
                (true, true) => "Add an emoji",
                (true, false) => "Add a picture",
                (false, true) => "Pick the emoji picture",
                (false, false) => "Pick a picture",
            },
            ButtonKind::Outline,
            palette,
            cx.listener(|this, _, window, cx| this.pick_pack_picture(window, cx)),
        )
        .disabled(awaiting || pack.is_none() && !can_name)
        .flex_none();
        // The name for the next emoji or picture added: searched by, and
        // written between colons. Without one, its file's name is used.
        let naming = text_field_with(
            "pack-picture-name",
            if editor.emoji {
                "Emoji name"
            } else {
                "Picture name"
            },
            &editor.picture_name,
            None,
            false,
            palette,
            window,
            cx,
        );
        let first =
            pack.is_some() && pack.map(|p| &p.id) == self.picker.packs.first().map(|p| &p.id);
        let actions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(add)
            .when(arranges && pack.is_some() && !first, |d| {
                d.child(
                    button(
                        "pack-up",
                        "Move up",
                        ButtonKind::Outline,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            this.change_edited_pack(PackChange::MoveUp, cx)
                        }),
                    )
                    .flex_none(),
                )
            })
            .when(pack.is_some() && !editor.confirming, |d| {
                d.child(
                    button(
                        "pack-remove",
                        "Remove pack",
                        ButtonKind::Outline,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            if let Some(editor) = &mut this.picker.editor {
                                editor.confirming = true;
                            }
                            cx.notify();
                        }),
                    )
                    .flex_none(),
                )
            });
        let confirm = pack.filter(|_| editor.confirming).map(|pack| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .t_small()
                        .text_color(palette.foreground)
                        .child(format!("Remove “{}” and its pictures?", pack.name)),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button(
                                "pack-keep",
                                "Keep",
                                ButtonKind::Secondary,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    if let Some(editor) = &mut this.picker.editor {
                                        editor.confirming = false;
                                    }
                                    cx.notify();
                                }),
                            )
                            .flex_none(),
                        )
                        .child(
                            button(
                                "pack-remove-confirm",
                                "Remove",
                                ButtonKind::Danger,
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.change_edited_pack(PackChange::Remove, cx);
                                    this.close_pack_editor(cx);
                                }),
                            )
                            .flex_none(),
                        ),
                )
        });
        div()
            .id("pack-editor")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .p_2()
            .child(head)
            .child(text_field_with(
                "pack-name",
                "Name",
                &editor.name,
                save,
                false,
                palette,
                window,
                cx,
            ))
            .children(hint)
            .children(pack.and_then(|pack| self.render_pack_look(pack, palette, cx)))
            .child(naming)
            .child(actions)
            .children(confirm)
            .child(div().flex().flex_col().gap_1().children(pictures))
            .into_any_element()
    }

    /// What the pack shows as and what its pictures are for, where it has
    /// that.
    fn render_pack_look(
        &self,
        pack: &ImagePack,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let usage = pack.usage?;
        let shown = self
            .chat
            .read(cx)
            .active()
            .and_then(|account| account.avatar_image(pack.avatar.as_deref()))
            .map_or_else(
                || icon(Icon::Image, 16., palette.muted_foreground).into_any_element(),
                |picture| picture.contain(PICTURE, PICTURE).into_any_element(),
            );
        let look = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(PICTURE))
                    .child(shown),
            )
            .child(
                button(
                    "pack-avatar",
                    if pack.own_avatar {
                        "Change picture"
                    } else {
                        "Set picture"
                    },
                    ButtonKind::Outline,
                    palette,
                    cx.listener(|this, _, window, cx| this.pick_pack_avatar(window, cx)),
                )
                .flex_none(),
            )
            .when(pack.own_avatar, |d| {
                d.child(
                    button(
                        "pack-avatar-remove",
                        "Remove picture",
                        ButtonKind::Outline,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            this.change_edited_pack(PackChange::SetAvatar(None), cx)
                        }),
                    )
                    .flex_none(),
                )
            });
        let uses = [
            (PackUsage::Both, "Emoji and stickers"),
            (PackUsage::Emoji, "Emoji"),
            (PackUsage::Stickers, "Stickers"),
        ];
        let uses = chip_row().children(uses.into_iter().enumerate().map(|(ix, (to, label))| {
            choice_chip(
                format!("pack-usage-{ix}"),
                label,
                None,
                to == usage,
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if to != usage {
                    this.change_edited_pack(PackChange::SetUsage(to), cx);
                }
            }))
        }));
        Some(div().flex().flex_col().gap_3().child(look).child(uses))
    }

    /// A picture of the pack with its name, to rename or remove.
    fn render_pack_picture(
        &self,
        editor: &PackEditor,
        ix: usize,
        image: &PackImage,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let small = |name: &str, glyph, label| {
            let id = SharedString::from(format!("{name}-{ix}"));
            (id, glyph, label)
        };
        let shown = self
            .chat
            .read(cx)
            .active()
            .and_then(|account| account.avatar_image(Some(&image.key)))
            .map_or_else(
                || icon(Icon::Image, 16., palette.muted_foreground).into_any_element(),
                |picture| picture.contain(PICTURE, PICTURE).into_any_element(),
            );
        let row = div()
            .flex()
            .items_center()
            .gap_2()
            .min_h(target_size(36.))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(PICTURE))
                    .child(shown),
            );
        if let Some((_, field)) = editor
            .renaming
            .as_ref()
            .filter(|(shortcode, _)| *shortcode == image.shortcode)
        {
            let save = icon_button_in(
                "picture-rename-save",
                Icon::Check,
                16.,
                palette.primary,
                "Save name",
                palette,
                cx.listener(|this, _, _, cx| this.rename_picture(cx)),
            )
            .into_any_element();
            return row
                .child(div().flex_1().min_w_0().child(bare_text_field(
                    "picture-name",
                    "Name of the picture",
                    field,
                    Some(save),
                    false,
                    palette,
                    window,
                    cx,
                )))
                .into_any_element();
        }
        let (rename, remove) = (image.shortcode.clone(), image.shortcode.clone());
        let (rename_id, glyph, label) = small("picture-rename", Icon::Pencil, "Rename");
        let row = row
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .t_body()
                    .text_color(palette.foreground)
                    .child(image.shortcode.clone()),
            )
            .child(icon_button_in(
                rename_id,
                glyph,
                16.,
                palette.muted_foreground,
                label,
                palette,
                cx.listener(move |this, _, window, cx| {
                    this.start_renaming_picture(rename.clone(), window, cx)
                }),
            ));
        let (remove_id, glyph, label) = small("picture-remove", Icon::Trash2, "Remove");
        row.child(icon_button_in(
            remove_id,
            glyph,
            16.,
            palette.muted_foreground,
            label,
            palette,
            cx.listener(move |this, _, _, cx| {
                this.change_edited_pack(PackChange::RemovePicture(remove.clone()), cx)
            }),
        ))
        .into_any_element()
    }
}

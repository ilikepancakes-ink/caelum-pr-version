// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The GIF tab of the picker: search and trending through KLIPY
//! with the user's own API key, categories to browse, and the GIFs the user
//! saved on this device. A GIF picked is downloaded and sent as an
//! attachment. Holding one saves it, or takes it out of the saved
//! ones; a pasted link to a `.gif` can be sent and saved the same way.

use std::collections::{HashMap, HashSet};

use caelum_core::gifs::{self, Gif, GifCategory};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use imagesize::ImageType;

use super::CaelumApp;
use crate::icons::{Icon, icon};
use crate::images::Picture;
use crate::theme::{Palette, Type as _};
use crate::widgets::{ButtonKind, button, on_long_press};
use crate::zoom::px;

/// Height of a GIF tile, and of a category tile.
const TILE: f32 = 96.;

/// What the GIF tab shows and is fetching.
#[derive(Default)]
pub(super) struct GifTab {
    categories: Vec<GifCategory>,
    results: Vec<Gif>,
    /// The search the results are for; empty is trending.
    shown_query: String,
    /// It shows the saved GIFs instead of search results.
    saved_only: bool,
    loading: bool,
    error: Option<String>,
    /// Answers to older searches are dropped: each fetch takes the
    /// next number, and only the latest one's answer is shown.
    generation: u64,
    /// Previews downloaded, by their address.
    previews: HashMap<String, Picture>,
    /// Previews being downloaded, so each is asked for once.
    fetching: HashSet<String>,
    /// A GIF is being downloaded to send.
    sending: bool,
}

impl CaelumApp {
    /// Shows the GIF tab, fetching categories and trending the first
    /// time.
    pub(super) fn show_gifs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker.stickers = false;
        self.picker.gifs = true;
        self.picker.editor = None;
        self.picker.input.update(cx, |input, cx| {
            input.set_placeholder("Search GIFs", window, cx);
        });
        if self.picker.gif.categories.is_empty() && !self.picker.gif.loading {
            self.fetch_gif_categories(cx);
            self.fetch_gifs(String::new(), cx);
        }
        cx.notify();
    }

    /// The user typed in the search field while the GIF tab shows.
    pub(super) fn gif_query_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.picker.input.read(cx).value().trim().to_owned();
        self.picker.gif.saved_only = false;
        if query == self.picker.gif.shown_query {
            return;
        }
        self.fetch_gifs(query, cx);
    }

    fn fetch_gif_categories(&mut self, cx: &mut Context<Self>) {
        let Some(base) = self.chat.read(cx).klipy_key().map(gifs::base) else {
            return;
        };
        let (tx, rx) = async_channel::bounded(1);
        self.chat.read(cx).spawn_net(async move {
            let _ = tx.send(gifs::categories(&base).await).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(categories)) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.picker.gif.categories = categories;
                    for category in &this.picker.gif.categories.clone() {
                        this.fetch_gif_preview(category.preview_url.clone(), cx);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Searches for `query`, or fetches trending where it is empty. A
    /// pasted `.gif` link is offered as itself instead.
    fn fetch_gifs(&mut self, query: String, cx: &mut Context<Self>) {
        self.picker.gif.shown_query = query.clone();
        self.picker.gif.error = None;
        if let Some(link) = gifs::gif_link(&query) {
            self.picker.gif.results = vec![Gif {
                slug: String::new(),
                title: "GIF from link".into(),
                preview_url: link.to_owned(),
                url: link.to_owned(),
                width: 0,
                height: 0,
            }];
            self.picker.gif.loading = false;
            self.fetch_gif_preview(link.to_owned(), cx);
            cx.notify();
            return;
        }
        let Some(base) = self.chat.read(cx).klipy_key().map(gifs::base) else {
            self.picker.gif.results.clear();
            self.picker.gif.loading = false;
            cx.notify();
            return;
        };
        self.picker.gif.loading = true;
        self.picker.gif.generation += 1;
        let generation = self.picker.gif.generation;
        let (tx, rx) = async_channel::bounded(1);
        self.chat.read(cx).spawn_net(async move {
            let page = if query.is_empty() {
                gifs::trending(&base, 1).await
            } else {
                gifs::search(&base, &query, 1).await
            };
            let _ = tx.send(page).await;
        });
        cx.spawn(async move |this, cx| {
            let Ok(page) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.picker.gif.generation != generation {
                    return;
                }
                this.picker.gif.loading = false;
                match page {
                    Ok(page) => {
                        this.picker.gif.results = page.gifs;
                        for gif in &this.picker.gif.results.clone() {
                            this.fetch_gif_preview(gif.preview_url.clone(), cx);
                        }
                    }
                    Err(e) => {
                        this.picker.gif.results.clear();
                        this.picker.gif.error = Some(format!("{e:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Downloads a preview to show in the grid, once per address.
    fn fetch_gif_preview(&mut self, url: String, cx: &mut Context<Self>) {
        if self.picker.gif.previews.contains_key(&url)
            || !self.picker.gif.fetching.insert(url.clone())
        {
            return;
        }
        let (tx, rx) = async_channel::bounded(1);
        let asked = url.clone();
        self.chat.read(cx).spawn_net(async move {
            let _ = tx.send(gifs::download(&asked).await).await;
        });
        cx.spawn(async move |this, cx| {
            let Ok(bytes) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.picker.gif.fetching.remove(&url);
                if let Ok(bytes) = bytes {
                    this.picker
                        .gif
                        .previews
                        .insert(url, Picture::new(ImageType::Gif, bytes.into()));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Downloads a GIF and sends it as an attachment in the open
    /// conversation, as a picture picked from the device is sent.
    fn send_gif(&mut self, gif: Gif, cx: &mut Context<Self>) {
        if self.picker.gif.sending {
            return;
        }
        let path = match self.chat.read(cx).gif_path(&gif.slug) {
            Ok(path) => path,
            Err(e) => {
                self.chat.update(cx, |chat, cx| {
                    chat.error = Some(format!("Could not save the GIF: {e}"));
                    cx.notify();
                });
                return;
            }
        };
        self.picker.gif.sending = true;
        let (tx, rx) = async_channel::bounded(1);
        let url = gif.url.clone();
        self.chat.read(cx).spawn_net(async move {
            let sent = async {
                let bytes = gifs::download(&url).await?;
                caelum_core::fs::write(&path, bytes)?;
                anyhow::Ok(path)
            }
            .await;
            let _ = tx.send(sent).await;
        });
        cx.spawn(async move |this, cx| {
            let Ok(sent) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.picker.gif.sending = false;
                match sent {
                    Ok(path) => {
                        this.open.emoji = None;
                        this.chat.update(cx, |chat, _| {
                            chat.send_file(path, String::new(), None, None, Vec::new());
                        });
                    }
                    Err(e) => {
                        this.chat.update(cx, |chat, cx| {
                            chat.error = Some(format!("Could not send the GIF: {e:#}"));
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Saves a GIF, or takes it out of the saved ones, and says so.
    pub(super) fn toggle_saved_gif(&mut self, gif: Gif, cx: &mut Context<Self>) {
        let saved = self.chat.read(cx).gif_saved(&gif.url);
        self.chat
            .update(cx, |chat, cx| chat.toggle_saved_gif(gif, cx));
        self.chat.update(cx, |chat, cx| {
            chat.set_notice(
                if saved {
                    "Removed from saved GIFs".into()
                } else {
                    "Saved. Find it under Saved in the GIF tab".into()
                },
                cx,
            );
        });
        cx.notify();
    }

    /// The GIF tab: Saved and the categories to browse, then the
    /// search results or trending in two columns.
    pub(super) fn render_gif_tab(
        &self,
        palette: &Palette,
        width: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let tab = &self.picker.gif;
        let tile_width = ((width - 24.) / 2.).max(80.);
        let saved = self.chat.read(cx).saved_gifs().to_vec();
        let query = self.picker.input.read(cx).value().trim().to_owned();
        let browsing = query.is_empty() && !tab.saved_only;

        let mut body = div()
            .id("gif-grid")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .p_2();

        if browsing {
            // Saved first, then Trending, then the categories, as
            // Discord lays them out.
            let mut tiles: Vec<AnyElement> = Vec::new();
            tiles.push(self.gif_category_tile(
                "Saved",
                saved.first().map(|gif| gif.preview_url.clone()),
                true,
                tile_width,
                palette,
                cx,
            ));
            tiles.push(self.gif_category_tile(
                "Trending GIFs",
                tab.results.first().map(|gif| gif.preview_url.clone()),
                false,
                tile_width,
                palette,
                cx,
            ));
            for category in &tab.categories {
                tiles.push(self.gif_category_tile(
                    &category.name,
                    Some(category.preview_url.clone()),
                    false,
                    tile_width,
                    palette,
                    cx,
                ));
            }
            let mut tiles = tiles.into_iter();
            let mut rows = Vec::new();
            while let Some(first) = tiles.next() {
                rows.push(
                    div()
                        .flex()
                        .gap_2()
                        .child(div().flex_1().child(first))
                        .children(tiles.next().map(|second| div().flex_1().child(second)))
                        .into_any_element(),
                );
            }
            body = body.children(rows);
            if self.chat.read(cx).klipy_key().is_none() {
                body = body.child(self.gif_note(
                    "GIF search needs your own KLIPY API key. Make a free account at \
                     partner.klipy.com, then add the key in Settings, under App, GIF \
                     search. Saved GIFs and pasted .gif links work without one.",
                    palette,
                ));
            }
        }

        if tab.saved_only {
            if saved.is_empty() {
                body = body.child(
                    self.gif_note("No saved GIFs yet. Hold a GIF to save it here.", palette),
                );
            } else {
                body = body.child(self.gif_grid(&saved, tile_width, palette, cx));
            }
        } else if !browsing || self.chat.read(cx).klipy_key().is_some() {
            if tab.loading {
                body = body.child(self.gif_note("Loading GIFs…", palette));
            } else if let Some(error) = &tab.error {
                body = body.child(self.gif_note(error, palette));
            } else if tab.results.is_empty() && !browsing {
                body = body.child(self.gif_note("No GIF has that name.", palette));
            } else {
                if browsing && !tab.results.is_empty() {
                    body = body.child(
                        div()
                            .t_meta()
                            .text_color(palette.muted_foreground)
                            .child("Trending"),
                    );
                }
                body = body.child(self.gif_grid(&tab.results, tile_width, palette, cx));
            }
        }
        if self.chat.read(cx).klipy_key().is_some() {
            body = body.child(
                div()
                    .flex()
                    .justify_center()
                    .pb_1()
                    .t_meta()
                    .text_color(palette.muted_foreground)
                    .child("Powered by KLIPY"),
            );
        }
        body.into_any_element()
    }

    fn gif_note(&self, text: &str, palette: &Palette) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .t_small()
            .text_center()
            .text_color(palette.muted_foreground)
            .child(text.to_owned())
            .into_any_element()
    }

    /// A Saved, Trending or category tile: its preview behind its name.
    fn gif_category_tile(
        &self,
        name: &str,
        preview: Option<String>,
        saved: bool,
        width: f32,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let query = name.to_owned();
        let picture = preview
            .as_ref()
            .and_then(|url| self.picker.gif.previews.get(url).cloned());
        div()
            .id(gpui::ElementId::Name(format!("gif-category-{name}").into()))
            .relative()
            .w(px(width))
            .h(px(TILE))
            .rounded(px(10.))
            .overflow_hidden()
            .bg(palette.muted)
            .cursor_pointer()
            .when_some(picture, |d, picture| d.child(picture.cover(width, TILE)))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .bg(gpui::black().opacity(0.35))
                    .text_color(gpui::white())
                    .t_name()
                    .when(saved, |d| d.child(icon(Icon::Star, 16., gpui::white())))
                    .child(name.to_owned()),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if saved {
                    this.picker.gif.saved_only = true;
                    for gif in &this.chat.read(cx).saved_gifs().to_vec() {
                        this.fetch_gif_preview(gif.preview_url.clone(), cx);
                    }
                    cx.notify();
                } else if query == "Trending GIFs" {
                    this.picker.input.update(cx, |input, cx| {
                        input.set_value("", window, cx);
                    });
                    this.picker.gif.saved_only = false;
                    this.fetch_gifs(String::new(), cx);
                } else {
                    this.picker.input.update(cx, |input, cx| {
                        input.set_value(query.clone(), window, cx);
                    });
                    this.picker.gif.saved_only = false;
                    this.fetch_gifs(query.clone(), cx);
                }
            }))
            .into_any_element()
    }

    /// GIFs in two columns. Tapping sends; holding saves or unsaves.
    fn gif_grid(
        &self,
        gifs: &[Gif],
        width: f32,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(gifs.chunks(2).map(|pair| {
                div()
                    .flex()
                    .gap_2()
                    .children(
                        pair.iter()
                            .map(|gif| self.gif_tile(gif, width, palette, cx)),
                    )
                    .into_any_element()
            }))
            .into_any_element()
    }

    fn gif_tile(&self, gif: &Gif, width: f32, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let saved = self.chat.read(cx).gif_saved(&gif.url);
        let picture = self.picker.gif.previews.get(&gif.preview_url).cloned();
        let send = gif.clone();
        let hold = gif.clone();
        let star = gif.clone();
        div()
            .id(gpui::ElementId::Name(format!("gif-{}", gif.url).into()))
            .relative()
            .w(px(width))
            .h(px(TILE))
            .rounded(px(10.))
            .overflow_hidden()
            .bg(palette.muted)
            .cursor_pointer()
            .when_some(picture, |d, picture| d.child(picture.cover(width, TILE)))
            .child(
                div().absolute().top_1().right_1().child(
                    button(
                        gpui::ElementId::Name(format!("gif-save-{}", gif.url).into()),
                        if saved { "Saved" } else { "Save" },
                        ButtonKind::Secondary,
                        palette,
                        cx.listener(move |this, _, _, cx| this.toggle_saved_gif(star.clone(), cx)),
                    )
                    .flex_none(),
                ),
            )
            .child(on_long_press({
                let entity = cx.entity();
                move |_, _, cx| {
                    let hold = hold.clone();
                    entity.update(cx, |this, cx| this.toggle_saved_gif(hold, cx));
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.send_gif(send.clone(), cx)))
            .into_any_element()
    }
}

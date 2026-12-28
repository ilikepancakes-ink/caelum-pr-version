// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Avatars and inline pictures. GPUI advances the frames of a RenderImage
//! while its window is active and respects the system's reduced-motion setting.
//! The pixels come from caelum-image.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use crate::zoom::px;
use gpui::{
    App, AppContext as _, Context, Entity, Global, ImageCacheError, ImageSource, RenderImage,
    SharedString, Styled as _, StyledImage as _, Subscription, WeakEntity,
};
use imagesize::ImageType;

type Loaded = Result<Arc<RenderImage>, ImageCacheError>;
/// Which picture, by the hash of its bytes, decoded for which size.
type Key = (u64, (u32, u32));

/// Pictures out of sight take at most this much, decoded.
const KEPT_BYTES: usize = 32 << 20;
/// A picture larger than this, decoded, is not kept once out of sight.
const KEPT_PICTURE: usize = KEPT_BYTES / 4;

/// A picture's frames once decoded, shared by every element that shows it at
/// that size.
struct Decoded(Option<Loaded>);

/// An element's hold on its picture.
struct Shown {
    decoded: Entity<Decoded>,
    _follow: Subscription,
}

/// The decoded pictures: those on screen, and the ones last shown, so that
/// scrolling back to them does not decode them again.
#[derive(Default)]
struct Pictures {
    all: HashMap<Key, WeakEntity<Decoded>>,
    /// The one shown longest ago first, and the bytes each takes.
    kept: Vec<(Key, Entity<Decoded>, usize)>,
}

impl Global for Pictures {}

impl Pictures {
    /// Keeps `decoded` once out of sight, letting go of the ones shown
    /// longest ago to make room.
    fn keep(&mut self, key: Key, decoded: Entity<Decoded>, bytes: usize) {
        if bytes > KEPT_PICTURE {
            return;
        }
        self.kept.retain(|(other, ..)| *other != key);
        self.kept.push((key, decoded, bytes));
        let mut total: usize = self.kept.iter().map(|(.., bytes)| bytes).sum();
        let mut gone = 0;
        while total > KEPT_BYTES {
            total -= self.kept[gone].2;
            gone += 1;
        }
        self.kept.drain(..gone);
    }

    /// The picture `key` names, if it is decoded or being decoded.
    fn find(&mut self, key: &Key) -> Option<Entity<Decoded>> {
        let decoded = self.all.get(key)?.upgrade()?;
        if let Some(ix) = self.kept.iter().position(|(other, ..)| other == key) {
            self.kept[ix..].rotate_left(1);
        }
        Some(decoded)
    }
}

/// What a decoded picture takes in memory.
fn decoded_bytes(image: &RenderImage) -> usize {
    (0..image.frame_count())
        .filter_map(|frame| image.as_bytes(frame))
        .map(<[u8]>::len)
        .sum()
}

/// Keep the encoded picture so the same avatar can be shown at different sizes.
#[derive(Clone)]
pub struct Picture {
    kind: ImageType,
    bytes: Arc<Vec<u8>>,
    hash: u64,
}

impl Picture {
    pub fn new(kind: ImageType, bytes: Arc<Vec<u8>>) -> Self {
        let mut hash = DefaultHasher::new();
        bytes.hash(&mut hash);
        Self {
            kind,
            bytes,
            hash: hash.finish(),
        }
    }

    /// The kind of picture and its encoded bytes.
    pub fn data(&self) -> (ImageType, Arc<Vec<u8>>) {
        (self.kind, self.bytes.clone())
    }

    /// How wide and tall it is, in its own pixels.
    pub fn size(&self) -> Option<(f32, f32)> {
        let size = imagesize::blob_size(&self.bytes).ok()?;
        let (width, height) = (size.width as f32, size.height as f32);
        (width > 0. && height > 0.).then_some((width, height))
    }

    pub fn cover(self, width: f32, height: f32) -> gpui::Img {
        self.cover_after(None, width, height)
    }

    /// [`cover`](Self::cover), with the blurred picture of a BlurHash shown
    /// while this one is being decoded.
    pub fn cover_after(self, blurhash: Option<String>, width: f32, height: f32) -> gpui::Img {
        gpui::img(self.source(width, height, blurhash))
            .w(px(width))
            .h(px(height))
            .object_fit(gpui::ObjectFit::Cover)
    }

    /// The whole picture, as large as fits `width` × `height`.
    pub fn contain(self, width: f32, height: f32) -> gpui::Img {
        gpui::img(self.source(width, height, None))
            .w(px(width))
            .h(px(height))
            .object_fit(gpui::ObjectFit::Contain)
    }

    /// The frames as [`Pictures`] shares them. They go by the physical size,
    /// so moving a window between screens picks up the new pixel density.
    fn source(self, width: f32, height: f32, blurhash: Option<String>) -> ImageSource {
        let Self { kind, bytes, hash } = self;
        let blurhash = blurhash.map(SharedString::from);
        ImageSource::from(move |window: &mut gpui::Window, cx: &mut gpui::App| {
            let scale = window.scale_factor() * crate::zoom::factor();
            let pixels = |side: f32| ((side * scale).round() as u32).max(1);
            let target = (pixels(width), pixels(height));
            let key = (hash, target);
            let shown = window.use_keyed_state(
                (
                    "picture",
                    hash ^ (u64::from(target.0) << 32 | u64::from(target.1)),
                ),
                cx,
                |_, cx: &mut Context<Shown>| {
                    let decoded = decoded(kind, &bytes, key, cx);
                    Shown {
                        _follow: cx.observe(&decoded, |_, _, cx| cx.notify()),
                        decoded,
                    }
                },
            );
            let picture = shown.read(cx).decoded.read(cx).0.clone();
            picture.or_else(|| blurred_frame(blurhash.as_ref()?, (width, height), window, cx))
        })
    }
}

/// The largest file [`FilePicture`] reads.
const FILE_BYTES: u64 = 64 << 20;

/// A small picture of a file on this device, once it is read. Only the small
/// one is kept: several photos would take a lot of memory.
pub struct FilePicture(Option<Arc<RenderImage>>);

impl FilePicture {
    /// Reads the picture at `path` to show it in a square with sides of `side`.
    pub fn read(path: std::path::PathBuf, side: f32, cx: &mut App) -> Entity<Self> {
        // Sharp on most screens, whichever the window is on by then.
        let pixels = (side * 2. * crate::zoom::factor()).round().max(1.) as u32;
        let read = async move {
            if caelum_core::fs::len(&path).ok()? > FILE_BYTES {
                return None;
            }
            let bytes = caelum_core::fs::read(&path).ok()?;
            let kind = imagesize::image_type(&bytes).ok()?;
            let target = (pixels, pixels);
            #[cfg(not(target_family = "wasm"))]
            let frames = caelum_image::decode_now(kind, &bytes, target);
            #[cfg(target_family = "wasm")]
            let frames = caelum_image::decode(kind, &bytes, target).await;
            // It stands still.
            frames.ok()?.into_iter().next()
        };
        #[cfg(not(target_family = "wasm"))]
        let read = cx.background_executor().spawn(read);
        cx.new(|cx: &mut Context<Self>| {
            cx.spawn(async move |picture, cx| {
                let Some(frame) = read.await else { return };
                let _ = picture.update(cx, |picture, cx| {
                    picture.0 = Some(Arc::new(RenderImage::new(vec![frame])));
                    cx.notify();
                });
            })
            .detach();
            cx.on_release(|picture, cx| {
                if let Some(image) = picture.0.take() {
                    cx.drop_image(image, None);
                }
            })
            .detach();
            Self(None)
        })
    }

    /// The picture, cut to a square. `None` until it is read, or if it cannot
    /// be shown.
    pub fn cover(&self, side: f32) -> Option<gpui::Img> {
        let image = self.0.clone()?;
        Some(
            gpui::img(ImageSource::Render(image))
                .size(px(side))
                .object_fit(gpui::ObjectFit::Cover),
        )
    }
}

/// The blurred picture that a BlurHash stands for, filling a box of this size
/// until the picture itself is there. `None` for a text that is no hash.
pub fn blurred(hash: &str, width: f32, height: f32) -> Option<gpui::Img> {
    // Cheap enough to see now whether it is one.
    caelum_image::blurhash::decode(hash, 1, 1)?;
    let hash = SharedString::from(hash.to_owned());
    let source = ImageSource::from(move |window: &mut gpui::Window, cx: &mut App| {
        blurred_frame(&hash, (width, height), window, cx)
    });
    Some(
        gpui::img(source)
            .w(px(width))
            .h(px(height))
            .object_fit(gpui::ObjectFit::Fill),
    )
}

/// The pixels of a BlurHash for a box of this shape, kept for as long as the
/// element that asks shows them.
fn blurred_frame(
    hash: &SharedString,
    shape: (f32, f32),
    window: &mut gpui::Window,
    cx: &mut App,
) -> Option<Loaded> {
    let mut key = DefaultHasher::new();
    (hash, shape.0.to_bits(), shape.1.to_bits()).hash(&mut key);
    let hash = hash.clone();
    let shown = window.use_keyed_state(("blurred", key.finish()), cx, |_, cx| {
        cx.on_release(|image: &mut Option<Arc<RenderImage>>, cx| {
            if let Some(image) = image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        let frame = caelum_image::blurred(&hash, shape)?;
        Some(Arc::new(RenderImage::new(vec![frame])))
    });
    shown.read(cx).clone().map(Ok)
}

/// The picture in `bytes` decoded as `key` says, now on its way if it was not.
fn decoded(kind: ImageType, bytes: &Arc<Vec<u8>>, key: Key, cx: &mut App) -> Entity<Decoded> {
    if let Some(decoded) = cx.default_global::<Pictures>().find(&key) {
        return decoded;
    }
    let bytes = bytes.clone();
    let target = key.1;
    let decoded = cx.new(|cx: &mut Context<Decoded>| {
        #[cfg(not(target_family = "wasm"))]
        let frames = cx
            .background_executor()
            .spawn(async move { caelum_image::decode_now(kind, &bytes, target) });
        // The browser build's only thread decodes, in slices.
        #[cfg(target_family = "wasm")]
        let frames = async move { caelum_image::decode(kind, &bytes, target).await };
        cx.spawn(async move |decoded, cx| {
            let result = frames
                .await
                .map(|frames| Arc::new(RenderImage::new(frames)))
                .map_err(ImageCacheError::from);
            let _ = decoded.update(cx, |slot, cx| {
                if let Ok(image) = &result {
                    let (entity, bytes) = (cx.entity(), decoded_bytes(image));
                    cx.default_global::<Pictures>().keep(key, entity, bytes);
                }
                slot.0 = Some(result);
                cx.notify();
            });
        })
        .detach();
        let id = cx.entity_id();
        cx.on_release(move |slot, cx| {
            if let Some(Ok(image)) = slot.0.take() {
                cx.drop_image(image, None);
            }
            // Another may have taken its place already.
            let all = &mut cx.default_global::<Pictures>().all;
            if all.get(&key).is_some_and(|other| other.entity_id() == id) {
                all.remove(&key);
            }
        })
        .detach();
        Decoded(None)
    });
    cx.default_global::<Pictures>()
        .all
        .insert(key, decoded.downgrade());
    decoded
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Preview;

    #[gpui::test]
    fn visible_image_advances_and_releases_frames(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, InteractiveElement as _, IntoElement, Render, Window, img};
        use std::{cell::RefCell, rc::Rc};

        struct View(Option<ImageSource>);
        impl Render for View {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                match &self.0 {
                    Some(source) => img(source.clone()).id("attachment").into_any_element(),
                    None => gpui::div().into_any_element(),
                }
            }
        }
        let bytes = include_bytes!("../../caelum-image/tests/images/two.png");
        let ImageSource::Custom(load) =
            Picture::new(ImageType::Png, Arc::new(bytes.to_vec())).source(6., 6., None)
        else {
            unreachable!()
        };
        let loaded = Rc::new(RefCell::new(None));
        let capture = loaded.clone();
        let picture = ImageSource::from(move |window: &mut Window, cx: &mut gpui::App| {
            let result = load(window, cx)?;
            capture.replace(Some(result.as_ref().unwrap().clone()));
            Some(result)
        });
        let (view, cx) = cx.add_window_view(|_, _| View(Some(picture)));
        cx.update(|window, _| window.activate_window());
        cx.simulate_scale_factor_change(1.);
        cx.run_until_parked();
        let first = loaded.take().expect("image decoded");
        assert_eq!(first.size(0).width.0, 6);
        cx.simulate_scale_factor_change(2.);
        cx.run_until_parked();
        let frames = loaded.take().expect("image decoded at new scale");
        assert_eq!(frames.size(0).width.0, 12);
        assert_eq!(frames.frame_count(), 2);
        std::thread::sleep(std::time::Duration::from_millis(110));
        cx.update(|window, cx| assert!(window.simulate_next_frame(cx) > 0));
        cx.run_until_parked();
        cx.update(|window, _| assert!(window.has_image_atlas_entry(&frames)));
        view.update(cx, |view, cx| {
            view.0 = None;
            cx.notify();
        });
        cx.run_until_parked();
        // Out of sight it is kept for a while, until others need the room.
        cx.update(|window, _| assert!(window.has_image_atlas_entry(&frames)));
        cx.update(|_, cx| cx.global_mut::<Pictures>().kept.clear());
        // GPUI releases entities dropped during a test draw on the next update.
        cx.update(|_, _| {});
        cx.update(|window, _| assert!(!window.has_image_atlas_entry(&frames)));
    }

    #[gpui::test]
    fn a_blurred_picture_shows_until_the_real_one_is_decoded(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, IntoElement, Render, Window, img};
        use std::{cell::RefCell, rc::Rc};

        struct View(ImageSource);
        impl Render for View {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                img(self.0.clone())
            }
        }
        let hash = "LEHV6nWB2yk8pyo0adR*.7kCMdnj";
        assert!(blurred(hash, 6., 6.).is_some());
        assert!(blurred("a picture", 6., 6.).is_none());
        let bytes = include_bytes!("../../caelum-image/tests/images/two.png");
        let ImageSource::Custom(load) = Picture::new(ImageType::Png, Arc::new(bytes.to_vec()))
            .source(6., 6., Some(hash.to_owned()))
        else {
            unreachable!()
        };
        let frames = Rc::new(RefCell::new(Vec::new()));
        let shown = frames.clone();
        let picture = ImageSource::from(move |window: &mut Window, cx: &mut gpui::App| {
            let result = load(window, cx);
            let frame = result.as_ref().and_then(|r| r.as_ref().ok());
            shown.borrow_mut().push(frame.map(|f| f.frame_count()));
            result
        });
        cx.add_window_view(|_, _| View(picture));
        cx.run_until_parked();
        let frames = frames.borrow();
        assert_eq!(frames.first(), Some(&Some(1)), "{frames:?}");
        assert_eq!(frames.last(), Some(&Some(2)), "{frames:?}");
    }

    #[gpui::test]
    fn a_picture_is_decoded_once_and_the_oldest_makes_room(cx: &mut gpui::TestAppContext) {
        let bytes = Arc::new(include_bytes!("../../caelum-image/tests/images/two.png").to_vec());
        let find = |n: u64, cx: &mut gpui::TestAppContext| {
            cx.update(|cx| decoded(ImageType::Png, &bytes, (n, (6, 6)), cx))
        };
        let first = find(1, cx);
        assert_eq!(first, find(1, cx));
        cx.run_until_parked();
        let id = first.entity_id();
        drop(first);
        assert_eq!(find(1, cx).entity_id(), id);

        let second = find(2, cx);
        cx.run_until_parked();
        // Shown again since, the first outlives the second.
        find(1, cx);
        cx.update(|cx| {
            let pictures = cx.global_mut::<Pictures>();
            let large = KEPT_BYTES / 4;
            for n in 10..13 {
                pictures.keep((n, (6, 6)), second.clone(), large);
            }
            pictures.keep((13, (6, 6)), second.clone(), large - pictures.kept[1].2);
            let kept: Vec<u64> = pictures.kept.iter().map(|((n, _), ..)| *n).collect();
            assert_eq!(kept, [1, 10, 11, 12, 13]);
            pictures.keep((14, (6, 6)), second.clone(), KEPT_PICTURE + 1);
            assert_eq!(pictures.kept.len(), 5);
        });
    }

    #[test]
    fn animated_previews_read_their_size() {
        for name in ["two.gif", "two.webp", "two.png", "two.avif"] {
            let path = format!(
                "{}/../caelum-image/tests/images/{name}",
                env!("CARGO_MANIFEST_DIR")
            );
            let bytes = std::fs::read(path).unwrap();
            assert!(
                matches!(
                    Preview::decode(Arc::new(bytes)),
                    Preview::Ready { size: (16, 16), .. }
                ),
                "{name}"
            );
        }
    }
}

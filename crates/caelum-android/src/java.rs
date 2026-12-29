// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Reads the numbers and bytes that the Java classes hand over. Nothing here
//! calls Java, so its tests run anywhere.

use std::sync::Mutex;

use caelum_call::peer::Turned;
use caelum_call::picture::I420;
use caelum_core::{Location, PushEndpoint, PushKeys, Still};
use caelum_ui::caret::CaretPicture;
use caelum_ui::ime::{Buffer, Edit, EditMenuAction};
use caelum_ui::select_handles::HandlePicture;
use caelum_ui::{BackgroundState, NotificationAction, PlaybackStatus, VideoFrame, VideoStatus};

/// Where what the activity was opened with goes: a channel to the window,
/// or, until it exists, a queue.
pub enum Opened<T> {
    Waiting(Vec<T>),
    Open(async_channel::Sender<T>),
}

impl<T> Opened<T> {
    /// Hands `item` to the window.
    pub fn push(opened: &Mutex<Self>, item: T) {
        match &mut *opened.lock().unwrap_or_else(|e| e.into_inner()) {
            Self::Waiting(queue) => queue.push(item),
            Self::Open(sender) => {
                sender.try_send(item).ok();
            }
        }
    }

    /// What came so far and what comes, for the window.
    pub fn receive(opened: &Mutex<Self>) -> async_channel::Receiver<T> {
        let (sender, receiver) = async_channel::unbounded();
        let mut opened = opened.lock().unwrap_or_else(|e| e.into_inner());
        if let Self::Waiting(queue) = &mut *opened {
            for item in queue.drain(..) {
                sender.try_send(item).ok();
            }
        }
        *opened = Self::Open(sender);
        receiver
    }
}

/// How accounts run while the app is closed, as
/// `im.caelum.app.StayConnected.state` says in bits. The name of the app that
/// pushes, and whether an account shares where the user is, are not in it.
pub fn background_state(bits: i32) -> BackgroundState {
    BackgroundState {
        stay_connected: bits & 1 != 0,
        decided: bits & 2 != 0,
        push: bits & 4 != 0,
        push_app: None,
        unrestricted: bits & 8 != 0,
        follows: bits & 16 != 0,
        shares: false,
    }
}

/// What the user pressed on a notification, as
/// `im.caelum.app.ConnectionService` calls it, and the reply they wrote.
pub fn notification_action(kind: &str, reply: Option<String>) -> Option<NotificationAction> {
    match (kind, reply) {
        ("read", _) => Some(NotificationAction::MarkRead),
        ("reply", Some(text)) => Some(NotificationAction::Reply(text)),
        ("decline", _) => Some(NotificationAction::Decline),
        _ => None,
    }
}

/// An account's push endpoint: none without a URL, and one that takes no
/// encrypted pushes unless both keys came.
pub fn push_endpoint(
    url: Option<String>,
    p256dh: Option<String>,
    auth: Option<String>,
) -> Option<PushEndpoint> {
    let keys = p256dh.zip(auth);
    Some(PushEndpoint {
        url: url?,
        keys: keys.map(|(p256dh, auth)| PushKeys { p256dh, auth }),
        gateway: None,
    })
}

/// Where the device is, and how many metres off that may be, below zero when
/// not known.
pub fn location(latitude: f64, longitude: f64, accuracy: f64) -> Option<Location> {
    let mut here = Location::new(latitude, longitude)?;
    here.accuracy = (accuracy >= 0.).then_some(accuracy);
    Some(here)
}

/// What the keyboard made of a field. Below zero, nothing is composed.
pub fn edit(
    text: String,
    (anchor, caret): (i32, i32),
    (start, end): (i32, i32),
    enter: bool,
) -> Edit {
    Edit {
        buffer: Buffer {
            text,
            anchor: anchor.max(0) as usize,
            caret: caret.max(0) as usize,
        },
        composing: (start >= 0 && end > start).then_some(start as usize..end as usize),
        enter,
    }
}

/// What was picked in the menu, as `GpuiInputActivity` numbers it.
pub fn edit_menu_action(number: i32) -> EditMenuAction {
    match number {
        0 => EditMenuAction::Cut,
        1 => EditMenuAction::Copy,
        2 => EditMenuAction::Paste,
        3 => EditMenuAction::SelectAll,
        _ => EditMenuAction::Closed,
    }
}

/// A drawn picture: its width, then the pixels as 0xAARRGGBB.
pub fn drawn(values: &[i32]) -> Option<HandlePicture> {
    let (&width, pixels) = values.split_first().filter(|(width, _)| **width > 0)?;
    Some(HandlePicture {
        width: width as u32,
        height: (pixels.len() / width as usize) as u32,
        bgra: pixels.iter().flat_map(|p| p.to_le_bytes()).collect(),
    })
}

/// A drawn caret: the room left of the line and above it, then the picture.
pub fn drawn_caret(values: &[i32]) -> Option<CaretPicture> {
    let [left, top, picture @ ..] = values else {
        return None;
    };
    Some(CaretPicture {
        picture: drawn(picture)?,
        inset: (*left as u32, *top as u32),
    })
}

/// How a sound or a video plays, from its position and duration in
/// milliseconds, below zero when not known, whether it plays and whether it
/// is over.
pub fn playback([position, duration, playing, finished]: [i64; 4]) -> PlaybackStatus {
    PlaybackStatus {
        position_ms: u64::try_from(position).unwrap_or(0),
        duration_ms: u64::try_from(duration).ok().filter(|d| *d > 0),
        playing: playing != 0,
        finished: finished != 0,
    }
}

/// What `im.caelum.app.Video.status` says of a video.
pub fn video_status(values: [i64; 9]) -> VideoStatus {
    let [
        position,
        duration,
        playing,
        loading,
        finished,
        muted,
        failed,
        width,
        height,
    ] = values;
    let side = |side: i64| u32::try_from(side).ok().filter(|&s| s > 0);
    VideoStatus {
        playback: playback([position, duration, playing, finished]),
        loading: loading != 0,
        muted: muted != 0,
        size: side(width).zip(side(height)),
        error: (failed != 0).then(|| "Android cannot play this video".to_owned()),
    }
}

/// The numbers a buffer of pixels starts with, and the pixels: those of a
/// picture whose size is in the last two.
fn numbers_and_pixels<const N: usize>(bytes: &[u8]) -> Option<([u32; N], &[u8])> {
    let (header, pixels) = bytes.split_at_checked(N * 4)?;
    let mut numbers = [0; N];
    for (number, bytes) in numbers.iter_mut().zip(header.as_chunks().0) {
        *number = u32::from_ne_bytes(*bytes);
    }
    let [.., width, height] = numbers.as_slice() else {
        return None;
    };
    let length = (*width as usize).checked_mul(*height as usize)?;
    // The buffer may be larger.
    Some((numbers, pixels.get(..length.checked_mul(4)?)?))
}

/// The picture in the buffer that `im.caelum.app.Video.frame` filled.
pub fn video_frame(bytes: &[u8]) -> Option<VideoFrame> {
    let ([width, height], bgra) = numbers_and_pixels(bytes)?;
    Some(VideoFrame {
        width,
        height,
        bgra: bgra.to_vec(),
    })
}

/// What `im.caelum.app.Video.still` wrote into a buffer: the size and the
/// duration of the video, then a picture of it as RGBA.
pub fn still(bytes: &[u8]) -> Option<Still> {
    let ([width, height, duration, w, h], rgba) = numbers_and_pixels(bytes)?;
    let mut bgra = rgba.to_vec();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Still {
        size: (width, height),
        duration_ms: Some(duration.into()).filter(|&duration| duration > 0),
        picture_size: (w, h),
        bgra,
    })
}

/// A picture of the camera as Android gives it: three planes, whose lines
/// may be apart, as the samples of the two for color may.
pub struct Planes<'a> {
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub width: i32,
    pub height: i32,
    pub y_stride: i32,
    pub color_stride: i32,
    pub color_step: i32,
    /// How far it is turned to the right, in degrees.
    pub turn: i32,
}

impl Planes<'_> {
    /// The picture, upright, unless the planes are smaller than they should
    /// be.
    pub fn picture(&self) -> Option<I420> {
        let side = |side: i32| usize::try_from(side).ok().filter(|side| *side > 0);
        let whole = (side(self.width)?, side(self.height)?);
        let half = (whole.0.div_ceil(2), whole.1.div_ceil(2));
        let (color, step) = (side(self.color_stride)?, side(self.color_step)?);
        let (width, height) = (whole.0 as u32, whole.1 as u32);
        let mut data = Vec::with_capacity(I420::length(width, height));
        plane(&mut data, self.y, whole, side(self.y_stride)?, 1)?;
        plane(&mut data, self.u, half, color, step)?;
        plane(&mut data, self.v, half, color, step)?;
        let turned = match self.turn {
            90 => Turned::Quarter,
            180 => Turned::Half,
            270 => Turned::ThreeQuarters,
            _ => Turned::Upright,
        };
        let picture = I420 {
            width,
            height,
            data,
        };
        Some(picture.upright(turned))
    }
}

/// Copies one plane of a picture, whose lines and samples may be apart.
fn plane(
    to: &mut Vec<u8>,
    from: &[u8],
    (width, height): (usize, usize),
    stride: usize,
    step: usize,
) -> Option<()> {
    for line in 0..height {
        let line = from.get(line * stride..)?;
        let line = line.get(..(width - 1) * step + 1)?;
        match step {
            1 => to.extend_from_slice(line),
            _ => to.extend(line.iter().step_by(step)),
        }
    }
    Some(())
}

/// The first `length` bytes as samples of sound.
pub fn samples(bytes: &[u8], length: i32) -> Vec<f32> {
    let length = usize::try_from(length).unwrap_or(0).min(bytes.len());
    let samples = bytes[..length].as_chunks::<2>().0.iter();
    samples
        .map(|sample| f32::from(i16::from_ne_bytes(*sample)) / 32768.)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer(numbers: &[u32], pixels: &[u8]) -> Vec<u8> {
        let numbers = numbers.iter().flat_map(|n| n.to_ne_bytes());
        numbers.chain(pixels.iter().copied()).collect()
    }

    #[test]
    fn what_came_before_the_window_waits_for_it() {
        let opened = Mutex::new(Opened::Waiting(Vec::new()));
        Opened::push(&opened, 1);
        Opened::push(&opened, 2);
        let window = Opened::receive(&opened);
        Opened::push(&opened, 3);
        let got: Vec<i32> = std::iter::from_fn(|| window.try_recv().ok()).collect();
        assert_eq!(got, [1, 2, 3]);
        // A new window, after the activity was made again.
        let window = Opened::receive(&opened);
        assert!(window.is_empty());
        Opened::push(&opened, 4);
        assert_eq!(window.try_recv(), Ok(4));
    }

    #[test]
    fn each_bit_says_one_thing_of_the_background() {
        assert_eq!(background_state(0), BackgroundState::default());
        let state = background_state(1 | 4 | 16);
        assert!(state.stay_connected && state.push && state.follows);
        assert!(!state.decided && !state.unrestricted && !state.shares);
        let state = background_state(2 | 8);
        assert!(state.decided && state.unrestricted);
        assert!(!state.stay_connected && !state.push && !state.follows);
    }

    #[test]
    fn a_reply_needs_its_text() {
        let text = || Some("Yes".to_owned());
        assert_eq!(
            notification_action("read", None),
            Some(NotificationAction::MarkRead)
        );
        assert_eq!(
            notification_action("reply", text()),
            Some(NotificationAction::Reply("Yes".into()))
        );
        assert_eq!(
            notification_action("decline", None),
            Some(NotificationAction::Decline)
        );
        assert_eq!(notification_action("reply", None), None);
        assert_eq!(notification_action("shout", text()), None);
    }

    #[test]
    fn an_endpoint_has_both_keys_or_none() {
        let some = |text: &str| Some(text.to_owned());
        assert_eq!(push_endpoint(None, some("key"), some("auth")), None);
        let endpoint = push_endpoint(some("https://push"), some("key"), some("auth"));
        let endpoint = endpoint.unwrap();
        assert_eq!(endpoint.url, "https://push");
        assert_eq!(endpoint.keys.unwrap().auth, "auth");
        let endpoint = push_endpoint(some("https://push"), some("key"), None);
        assert_eq!(endpoint.unwrap().keys, None);
    }

    #[test]
    fn a_place_says_how_exact_it_is_if_known() {
        assert_eq!(location(52.5, 13.4, 8.).unwrap().accuracy, Some(8.));
        assert_eq!(location(52.5, 13.4, -1.).unwrap().accuracy, None);
        assert!(location(f64::NAN, 13.4, 8.).is_none());
    }

    #[test]
    fn a_field_composes_only_what_the_keyboard_says() {
        let edit = |composing| edit("Hello".into(), (-1, 5), composing, false);
        let typed = edit((0, 5));
        assert_eq!((typed.buffer.anchor, typed.buffer.caret), (0, 5));
        assert_eq!(typed.composing, Some(0..5));
        assert_eq!(edit((-1, -1)).composing, None);
        assert_eq!(edit((3, 3)).composing, None);
    }

    #[test]
    fn a_closed_menu_picks_nothing() {
        assert_eq!(edit_menu_action(0), EditMenuAction::Cut);
        assert_eq!(edit_menu_action(3), EditMenuAction::SelectAll);
        assert_eq!(edit_menu_action(-1), EditMenuAction::Closed);
    }

    #[test]
    fn drawn_pictures_have_their_width_first() {
        // Two by two, the first pixel red.
        let picture = [2, 0xffff_0000_u32 as i32, 0, 0, 0];
        let handle = drawn(&picture).unwrap();
        assert_eq!((handle.width, handle.height), (2, 2));
        assert_eq!(handle.bgra[..4], [0, 0, 0xff, 0xff]);
        assert_eq!(handle.bgra.len(), 16);
        // Null comes as nothing.
        assert!(drawn(&[]).is_none());
        assert!(drawn(&[0]).is_none());

        let caret = drawn_caret(&[&[3, 4], picture.as_slice()].concat()).unwrap();
        assert_eq!(caret.inset, (3, 4));
        assert_eq!(caret.picture.width, 2);
        assert!(drawn_caret(&[3, 4]).is_none());
        assert!(drawn_caret(&[3]).is_none());
    }

    #[test]
    fn a_video_says_what_it_knows() {
        let status = video_status([1500, 60_000, 1, 0, 0, 1, 0, 640, 480]);
        assert_eq!(status.playback.position_ms, 1500);
        assert_eq!(status.playback.duration_ms, Some(60_000));
        assert!(status.playback.playing && status.muted);
        assert!(!status.playback.finished && !status.loading);
        assert_eq!(status.size, Some((640, 480)));
        assert_eq!(status.error, None);
        // Before it knows anything.
        let status = video_status([-1, -1, 0, 1, 0, 0, 1, 0, 0]);
        assert_eq!(status.playback.position_ms, 0);
        assert_eq!(status.playback.duration_ms, None);
        assert_eq!(status.size, None);
        assert!(status.loading && status.error.is_some());
    }

    #[test]
    fn a_frame_may_come_in_a_larger_buffer() {
        let pixels: Vec<u8> = (0..12).collect();
        let frame = video_frame(&buffer(&[1, 2], &pixels)).unwrap();
        assert_eq!((frame.width, frame.height), (1, 2));
        assert_eq!(frame.bgra, pixels[..8]);
        assert!(video_frame(&buffer(&[2, 2], &pixels)).is_none());
        assert!(video_frame(&buffer(&[u32::MAX, u32::MAX], &pixels)).is_none());
        assert!(video_frame(&[0; 7]).is_none());
    }

    #[test]
    fn a_still_has_its_colors_the_other_way_round() {
        let read = still(&buffer(&[1920, 1080, 0, 1, 1], &[1, 2, 3, 4])).unwrap();
        assert_eq!(read.size, (1920, 1080));
        assert_eq!(read.duration_ms, None);
        assert_eq!(read.picture_size, (1, 1));
        assert_eq!(read.bgra, [3, 2, 1, 4]);
        let read = still(&buffer(&[1, 1, 900, 0, 0], &[])).unwrap();
        assert_eq!(read.duration_ms, Some(900));
    }

    /// Three by two, with a spare byte after each line, and the two colors
    /// in one another's gaps.
    const PLANES: Planes = Planes {
        y: &[1, 2, 3, 0, 4, 5, 6],
        u: &[7, 9, 8],
        v: &[9, 8, 10],
        width: 3,
        height: 2,
        y_stride: 4,
        color_stride: 4,
        color_step: 2,
        turn: 0,
    };

    #[test]
    fn the_planes_of_the_camera_are_put_together() {
        let picture = PLANES.picture().unwrap();
        assert_eq!((picture.width, picture.height), (3, 2));
        assert_eq!(picture.data, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        let turned = Planes { turn: 90, ..PLANES }.picture().unwrap();
        assert_eq!((turned.width, turned.height), (2, 3));
        assert_eq!(turned.data[..6], [4, 1, 5, 2, 6, 3]);
    }

    #[test]
    fn a_picture_smaller_than_it_says_is_left_out() {
        let y = &PLANES.y[..6];
        assert!(Planes { y, ..PLANES }.picture().is_none());
        let v = &PLANES.v[..2];
        assert!(Planes { v, ..PLANES }.picture().is_none());
        for nothing in [0, -1] {
            let width = nothing;
            assert!(Planes { width, ..PLANES }.picture().is_none());
            let color_step = nothing;
            let planes = Planes {
                color_step,
                ..PLANES
            };
            assert!(planes.picture().is_none());
        }
    }

    #[test]
    fn sound_comes_as_16_bits_a_sample() {
        let bytes: Vec<u8> = [0_i16, -32768, 16384]
            .iter()
            .flat_map(|sample| sample.to_ne_bytes())
            .collect();
        assert_eq!(samples(&bytes, 6), [0., -1., 0.5]);
        assert_eq!(samples(&bytes, 4), [0., -1.]);
        assert_eq!(samples(&bytes, 100).len(), 3);
        assert!(samples(&bytes, -1).is_empty());
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The UI's videos through `caelum-video`.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use caelum_audio::Audio;
use caelum_core::{Arriving, Still, StillReader};
use caelum_ui::{PlaybackStatus, VideoDevice, VideoFrame, VideoPlayer, VideoStatus};

use caelum_video::Source;

use crate::audio::ms;

/// Its sound goes through the audio messages' device.
pub struct DesktopVideo(pub Rc<Audio>);

impl VideoDevice for DesktopVideo {
    fn open(&self, path: &Path, _mime: &str) -> Result<Rc<dyn VideoPlayer>, String> {
        self.play(Source::File(path.to_owned()))
    }

    fn plays_early(&self) -> bool {
        true
    }

    fn open_arriving(
        &self,
        file: Arc<Arriving>,
        _mime: &str,
    ) -> Result<Rc<dyn VideoPlayer>, String> {
        self.play(Source::Arriving(file))
    }
}

impl DesktopVideo {
    fn play(&self, source: Source) -> Result<Rc<dyn VideoPlayer>, String> {
        let player =
            caelum_video::Player::open(source, self.0.clone()).map_err(|e| format!("{e:#}"))?;
        Ok(Rc::new(Player(player)))
    }
}

/// Finds out what a video looks like, on a thread of its own.
pub fn still_reader() -> StillReader {
    Arc::new(|path, max| {
        let (found, still) = async_channel::bounded(1);
        let read = move || match caelum_video::still(&path, (max, max)) {
            Ok(still) => {
                let _ = found.try_send(Still {
                    size: still.size,
                    duration_ms: still.duration.map(ms),
                    picture_size: (still.frame.width, still.frame.height),
                    bgra: still.frame.bgra,
                });
            }
            Err(e) => log::info!("no picture of a video: {e:#}"),
        };
        let thread = std::thread::Builder::new().name("caelum-still".into());
        if let Err(e) = thread.spawn(read) {
            log::warn!("no picture of a video: {e}");
        }
        still
    })
}

struct Player(caelum_video::Player);

impl VideoPlayer for Player {
    fn play(&self) {
        self.0.play();
    }

    fn pause(&self) {
        self.0.pause();
    }

    fn seek(&self, position_ms: u64) {
        self.0.seek(Duration::from_millis(position_ms));
    }

    fn set_muted(&self, muted: bool) {
        self.0.set_muted(muted);
    }

    fn status(&self) -> VideoStatus {
        let status = self.0.status();
        VideoStatus {
            playback: PlaybackStatus {
                position_ms: ms(status.position),
                duration_ms: status.duration.map(ms),
                playing: status.playing,
                finished: status.finished,
            },
            loading: status.loading,
            muted: status.muted,
            size: status.size,
            error: status.error,
        }
    }

    fn frame(&self, fit: (u32, u32)) -> Option<VideoFrame> {
        self.0.frame(fit).map(|frame| VideoFrame {
            width: frame.width,
            height: frame.height,
            bgra: frame.bgra,
        })
    }
}

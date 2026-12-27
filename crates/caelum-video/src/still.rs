// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What a video starts with, to show before it plays.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context as _, Result};

use crate::VideoFrame;
use crate::convert::Converter;
use crate::decode::Decoder;
use crate::media::{self, Source};
use crate::player::{MOST_DAMAGED, duration, read};

/// A video's first picture, and what the file says of the whole.
pub struct Still {
    pub frame: VideoFrame,
    /// The video's width and height in pixels.
    pub size: (u32, u32),
    pub duration: Option<Duration>,
}

/// Reads the video at `path`, for its first picture to show in `fit`. This
/// decodes some of it, so it belongs on a background thread.
pub fn still(path: &Path, fit: (u32, u32)) -> Result<Still> {
    let source = Source::File(path.to_owned());
    let media = media::open(&source)?;
    let mut file = source.input()?;
    let mut decoder = Decoder::new(&media.codec, media.color)?;
    let (mut encoded, mut pictures, mut damaged) = (Vec::new(), Vec::new(), 0);
    // Those before the film's start only help to decode the others.
    let first = |pictures: &[(media::Micros, _)]| pictures.iter().position(|(at, _)| *at >= 0);
    for sample in &media.samples {
        let decoded = read(&mut *file, sample.offset, sample.size, &mut encoded)
            .and_then(|()| decoder.decode(&encoded, sample.at, sample.key, &mut pictures));
        if let Err(e) = decoded {
            damaged += 1;
            if damaged >= MOST_DAMAGED {
                return Err(e);
            }
        }
        if first(&pictures).is_some() {
            break;
        }
    }
    if first(&pictures).is_none() {
        decoder.finish(&mut pictures);
    }
    let which = first(&pictures).unwrap_or(0);
    let (_, picture) = pictures
        .get(which)
        .context("none of its pictures can be decoded")?;
    let size = match media.size {
        (0, _) | (_, 0) => (picture.width, picture.height),
        size => size,
    };
    Ok(Still {
        frame: Converter::default().convert(picture, decoder.color, media.rotation, fit)?,
        size: media.rotation.turned(size),
        duration: Some(duration(media.duration)).filter(|d| !d.is_zero()),
    })
}

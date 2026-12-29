// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Decodes the pictures that others send in a call. This device sends VP8
//! only, but some clients send what their hardware encodes. The decoders are
//! those of caelum-video, which plays files.

use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use rust_h264::nal::{NalUnitType, parse_annex_b, parse_sps_info};

use crate::peer::Codec;
use crate::picture::I420;

/// Larger ones than 4K do not come from a call.
const MOST_PIXELS: u64 = 4096 * 2304;
/// The most memory for the pictures of an AV1 stream.
const AV1_MEMORY: usize = 1 << 30;
/// Cores that decode one picture, where a codec shares it among them. The
/// others in the call have pictures too.
const THREADS: usize = 4;
/// What starts each time in an AV1 stream (its specification, section 5.6),
/// which RTP leaves out.
const AV1_DELIMITER: [u8; 2] = [0x12, 0];

pub enum Decoder {
    Vp8(Box<vp8_decoder::Decoder>),
    H264(Box<rust_h264::decoder::Decoder>),
    Vp9(Box<rusty_vp9::Vp9Decoder>),
    Av1(Box<av1oxide::Decoder>),
}

impl Decoder {
    pub fn new(codec: Codec) -> Result<Self> {
        Ok(match codec {
            Codec::Opus => bail!("sound is no picture"),
            Codec::Vp8 => {
                let mut decoder = vp8_decoder::Decoder::new();
                decoder.set_max_pixels(MOST_PIXELS);
                Self::Vp8(Box::new(decoder))
            }
            Codec::H264 => Self::H264(Box::default()),
            Codec::Vp9 => Self::Vp9(Box::default()),
            Codec::Av1 => {
                let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
                Self::Av1(Box::new(av1oxide::Decoder::new(av1oxide::Config {
                    n_threads: threads.min(THREADS),
                    // None waits for the next.
                    max_frame_delay: 1,
                    allocation_limit: Some(AV1_MEMORY),
                    frame_size_limit: MOST_PIXELS,
                    ..Default::default()
                })?))
            }
        })
    }

    /// The picture of a frame, if it is one to show. It comes in several
    /// parts where it has several sizes, of which the last is the largest.
    pub fn decode(&mut self, parts: &[Arc<[u8]>]) -> Result<Option<I420>> {
        let mut shown = None;
        for part in parts {
            shown = self.decode_part(part)?.or(shown);
        }
        Ok(shown)
    }

    fn decode_part(&mut self, data: &[u8]) -> Result<Option<I420>> {
        match self {
            Self::Vp8(decoder) => Ok(decoder.decode(data)?.map(|shown| I420 {
                width: shown.width,
                height: shown.height,
                data: shown.to_i420(),
            })),
            Self::H264(decoder) => {
                for nal in &parse_annex_b(data) {
                    if nal.nal_unit_type == NalUnitType::Sps {
                        let sps = parse_sps_info(nal)?;
                        ensure_size(sps.coded_width, sps.coded_height)?;
                    }
                    decoder.decode_nal(nal)?;
                }
                // Calls show pictures in the order they come in.
                decoder.flush().map(I420::try_from).transpose()
            }
            Self::Vp9(decoder) => {
                let mut bits = rusty_vp9::BitReader::new(data);
                // The size may be that of one before, which was looked at.
                if let Ok(header) = rusty_vp9::parse_uncompressed_header(&mut bits, &[(0, 0); 8]) {
                    ensure_size(header.width, header.height)?;
                }
                let failed = |e: rusty_vp9::Error| anyhow!("{e:?}");
                decoder.push(data, None).map_err(failed)?;
                let mut shown = None;
                loop {
                    match decoder.next_frame() {
                        Ok(frame) => shown = Some(frame),
                        Err(rusty_vp9::Error::Again) => break,
                        Err(e) => return Err(failed(e)),
                    }
                }
                shown.map(I420::try_from).transpose()
            }
            Self::Av1(decoder) => {
                let data = [&AV1_DELIMITER, data].concat();
                decoder.send_packet(&av1oxide::Packet::new(&data))?;
                let mut shown = None;
                while let Some(frame) = decoder.receive_frame()? {
                    shown = Some(frame);
                }
                shown.as_ref().map(I420::try_from).transpose()
            }
        }
    }
}

fn ensure_size(width: u32, height: u32) -> Result<()> {
    ensure!(
        u64::from(width) * u64::from(height) <= MOST_PIXELS,
        "a picture of {width} × {height} is too large"
    );
    Ok(())
}

const UNKNOWN_COLORS: &str = "a picture with colors no call has";

impl TryFrom<rust_h264::decoder::Frame> for I420 {
    type Error = anyhow::Error;

    fn try_from(frame: rust_h264::decoder::Frame) -> Result<Self> {
        use rust_h264::decoder::ChromaFormat::Yuv420;
        ensure!(
            frame.bit_depth == 8 && frame.chroma_format == Yuv420,
            UNKNOWN_COLORS
        );
        let colors = frame.chroma_width() as usize;
        Self::from_planes(
            (frame.width, frame.height),
            [&frame.y, &frame.u, &frame.v],
            [frame.width as usize, colors, colors],
        )
    }
}

impl TryFrom<rusty_vp9::DecodedFrame> for I420 {
    type Error = anyhow::Error;

    fn try_from(frame: rusty_vp9::DecodedFrame) -> Result<Self> {
        let layout = (frame.bit_depth, frame.subsampling_x, frame.subsampling_y);
        ensure!(layout == (8, 1, 1), UNKNOWN_COLORS);
        let ([y, u, v], [luma, colors, _]) = (&frame.planes[..], &frame.strides[..]) else {
            bail!("no picture");
        };
        Self::from_planes(
            (frame.width, frame.height),
            [y, u, v],
            [*luma, *colors, *colors],
        )
    }
}

impl TryFrom<&av1oxide::Frame> for I420 {
    type Error = anyhow::Error;

    fn try_from(frame: &av1oxide::Frame) -> Result<Self> {
        use av1oxide::ChromaFormat::C420;
        ensure!(
            frame.bit_depth().bits() == 8 && frame.chroma_format() == C420,
            UNKNOWN_COLORS
        );
        let planes = frame.planes();
        let [y, u, v] = planes.first_chunk().context("no picture")?;
        Self::from_planes(
            (
                u32::try_from(frame.width())?,
                u32::try_from(frame.height())?,
            ),
            [y.data(), u.data(), v.data()],
            [y.stride(), u.stride(), v.stride()],
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The frames of a small clip, red on the left and blue on the right,
    /// made with FFmpeg's `color`, `hstack` and `scroll` filters.
    pub fn sample(codec: Codec) -> Vec<Vec<u8>> {
        let frames = match codec {
            Codec::H264 => {
                // Each starts with a delimiter.
                let data = include_bytes!("../tests/pictures/h264.h264");
                let mark = [0, 0, 0, 1, 9];
                let starts = data.windows(5).enumerate().filter(|(_, w)| *w == mark);
                let mut ends: Vec<usize> = starts.map(|(at, _)| at).collect();
                ends.push(data.len());
                ends.windows(2).map(|w| data[w[0]..w[1]].to_vec()).collect()
            }
            Codec::Vp9 => ivf(include_bytes!("../tests/pictures/vp9.ivf")),
            Codec::Av1 => ivf(include_bytes!("../tests/pictures/av1.ivf")),
            Codec::Opus | Codec::Vp8 => unreachable!("this device makes those itself"),
        };
        assert_eq!(frames.len(), 6);
        frames
    }

    /// 32 bytes, then frames, each after its length and 8 bytes of time.
    fn ivf(data: &[u8]) -> Vec<Vec<u8>> {
        let mut rest = &data[32..];
        let mut frames = Vec::new();
        while let Some((head, tail)) = rest.split_first_chunk::<12>() {
            let length = u32::from_le_bytes(*head.first_chunk().unwrap());
            let (frame, tail) = tail.split_at(length as usize);
            frames.push(frame.to_vec());
            rest = tail;
        }
        frames
    }

    /// Red, then blue.
    pub fn assert_shown(shown: &I420) {
        assert_eq!((shown.width, shown.height), (320, 90));
        let (y, colors) = shown.data.split_at(320 * 90);
        let (u, v) = colors.split_at(160 * 45);
        let at = |x: usize| [y[45 * 320 + x], u[22 * 160 + x / 2], v[22 * 160 + x / 2]];
        for (is, wanted) in [(at(80), [81, 90, 240]), (at(240), [41, 240, 110])] {
            let near = is.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) < 12);
            assert!(near, "{is:?} instead of {wanted:?}");
        }
    }

    const CODECS: [Codec; 3] = [Codec::H264, Codec::Vp9, Codec::Av1];

    #[test]
    fn every_frame_shows_at_once() {
        for codec in CODECS {
            let mut decoder = Decoder::new(codec).unwrap();
            for frame in sample(codec) {
                let shown = decoder.decode(&[frame.into()]);
                assert_shown(&shown.unwrap().unwrap_or_else(|| panic!("no {codec:?}")));
            }
        }
    }

    /// Anyone in a call can send anything, and a panic would end the app.
    #[test]
    fn damaged_frames_do_not_panic() {
        let mut random = 1u32;
        let mut next = |below: usize| {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random as usize % below
        };
        for codec in CODECS {
            let frames = sample(codec);
            for _ in 0..400 {
                let mut decoder = Decoder::new(codec).unwrap();
                for frame in &frames {
                    let mut frame = frame.clone();
                    for _ in 0..next(4) {
                        let at = next(frame.len());
                        match next(3) {
                            0 => frame[at] = next(256) as u8,
                            1 => frame[at] ^= 1 << next(8),
                            _ => frame.truncate(at.max(1)),
                        }
                    }
                    let _ = decoder.decode(&[frame.into()]);
                }
            }
        }
    }
}

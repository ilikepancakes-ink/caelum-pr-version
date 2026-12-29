// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The encryption of each frame in a group call, which the server passes on
//! without being able to read it. It is the one of LiveKit's own clients,
//! so that they understand each other: AES-128-GCM with a key derived from
//! the sender's, the first bytes of a frame in the clear, and what it takes
//! to decrypt it at the end.

use std::collections::HashMap;

use aws_lc_rs::aead::{AES_128_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use aws_lc_rs::hkdf::{HKDF_SHA256, Salt};
use aws_lc_rs::rand;

use crate::peer::Codec;

const SALT: &[u8] = b"LKFrameEncryptionKey";
/// The length of the keys: 128 bits.
const KEY_LEN: usize = 16;
const TAG_LEN: usize = 16;

/// The first bytes, which say what kind of frame it is.
fn clear(codec: Codec, frame: &[u8]) -> usize {
    let length = match codec {
        Codec::Opus => 1,
        // RFC 6386, section 9.1: a frame that stands alone has a longer
        // header.
        Codec::Vp8 if frame.first().is_some_and(|first| first & 1 == 0) => 10,
        Codec::Vp8 => 3,
        Codec::H264 => slice(frame).map_or(0, |at| at + 2),
        // RTP says what they are. LiveKit's own web client encrypts no AV1.
        Codec::Vp9 | Codec::Av1 => 0,
    };
    length.min(frame.len())
}

/// Where the first part with pixels starts in a frame of H.264, after what
/// says how to read them (ITU-T H.264, section 7.4.1 and annex B).
fn slice(frame: &[u8]) -> Option<usize> {
    let starts = frame.windows(4).enumerate();
    let mut slices = starts.filter(|(_, w)| w[..3] == [0, 0, 1] && matches!(w[3] & 0x1f, 1 | 5));
    slices.next().map(|(at, _)| at + 3)
}

/// Without what keeps the encrypted bytes of H.264 from looking like the
/// start of something: a 3 after each two zeros.
fn unescaped(data: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &byte in data {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        plain.push(byte);
    }
    plain
}

fn derive(secret: &[u8]) -> Option<LessSafeKey> {
    let secret = Salt::new(HKDF_SHA256, SALT).extract(secret);
    let mut key = [0; KEY_LEN];
    secret
        .expand(&[&[0; 128]], &AES_128_GCM)
        .ok()?
        .fill(&mut key)
        .ok()?;
    Some(LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key).ok()?))
}

/// The keys of a call.
#[derive(Default)]
pub struct Keys {
    own: Option<(u8, LessSafeKey)>,
    /// Frames encrypted so far, which no two may count the same.
    sent: u64,
    theirs: HashMap<String, HashMap<u8, LessSafeKey>>,
}

impl Keys {
    /// What this device encrypts with from now on.
    pub fn set_own(&mut self, index: u8, secret: &[u8]) {
        if let Some(key) = derive(secret) {
            self.own = Some((index, key));
        }
    }

    pub fn set(&mut self, identity: &str, index: u8, secret: &[u8]) {
        if let Some(key) = derive(secret) {
            self.theirs
                .entry(identity.to_owned())
                .or_default()
                .insert(index, key);
        }
    }

    /// Encrypts a frame of this device's. None without a key.
    pub fn lock(&mut self, codec: Codec, frame: &[u8]) -> Option<Vec<u8>> {
        // Pauses in the sound are empty, and stay so.
        if frame.is_empty() {
            return Some(Vec::new());
        }
        let (index, key) = self.own.as_ref()?;
        let mut nonce = [0; NONCE_LEN];
        // The counter keeps them apart; the rest is as good as any.
        rand::fill(&mut nonce[..4]).ok()?;
        nonce[4..].copy_from_slice(&self.sent.to_be_bytes());
        self.sent += 1;
        let (header, body) = frame.split_at(clear(codec, frame));
        let mut sealed = Vec::with_capacity(frame.len() + TAG_LEN + NONCE_LEN + 2);
        sealed.extend_from_slice(header);
        sealed.extend_from_slice(body);
        let tag = key
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(header),
                &mut sealed[header.len()..],
            )
            .ok()?;
        sealed.extend_from_slice(tag.as_ref());
        sealed.extend_from_slice(&nonce);
        sealed.extend_from_slice(&[NONCE_LEN as u8, *index]);
        Some(sealed)
    }

    /// Decrypts a frame of someone's, if their key is known and it is
    /// theirs.
    pub fn unlock(&self, identity: &str, codec: Codec, frame: &[u8]) -> Option<Vec<u8>> {
        if frame.is_empty() {
            return Some(Vec::new());
        }
        let (header, sealed) = frame.split_at(clear(codec, frame));
        let mut body = match codec {
            Codec::H264 => unescaped(sealed),
            _ => sealed.to_vec(),
        };
        let [NONCE_LEN_BYTE, index] = body.split_off(body.len().checked_sub(2)?)[..] else {
            return None;
        };
        let nonce = body.split_off(body.len().checked_sub(NONCE_LEN)?);
        let key = self.theirs.get(identity)?.get(&index)?;
        let nonce = Nonce::try_assume_unique_for_key(&nonce).ok()?;
        let open = key
            .open_in_place(nonce, Aad::from(header), &mut body)
            .ok()?;
        Some([header, open].concat())
    }
}

const NONCE_LEN_BYTE: u8 = NONCE_LEN as u8;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_open_with_their_senders_key_only() {
        let mut sender = Keys::default();
        assert_eq!(sender.lock(Codec::Opus, b"\xf8voice"), None);
        sender.set_own(3, &[7; 32]);
        let mut receiver = Keys::default();
        receiver.set("ann", 3, &[7; 32]);
        receiver.set("bo", 3, &[8; 32]);

        let delta = b"\x01\x02\x03picture".to_vec();
        let key = [&b"\x10\x00\x00\x9d\x01\x2a0123"[..], &[5; 900]].concat();
        for (codec, frame, header) in [
            (Codec::Opus, b"\xf8voice".to_vec(), 1),
            (Codec::Vp8, delta, 3),
            (Codec::Vp8, key, 10),
        ] {
            let locked = sender.lock(codec, &frame).unwrap();
            assert_eq!(locked.len(), frame.len() + 30);
            assert_eq!(locked[..header], frame[..header]);
            assert_ne!(locked[header..frame.len()], frame[header..]);
            assert_eq!(locked[locked.len() - 2..], [12, 3]);
            assert_eq!(receiver.unlock("ann", codec, &locked), Some(frame));
            assert_eq!(receiver.unlock("bo", codec, &locked), None);
            assert_eq!(receiver.unlock("who", codec, &locked), None);
            let mut changed = locked.clone();
            changed[0] ^= 0x40;
            assert_eq!(receiver.unlock("ann", codec, &changed), None);
        }
        assert_eq!(receiver.unlock("ann", Codec::Opus, &[12, 3]), None);
        assert_eq!(receiver.unlock("ann", Codec::Opus, &[]), Some(Vec::new()));
        // The same frame never looks the same.
        let twice = [0, 1].map(|_| sender.lock(Codec::Opus, b"\xf8voice").unwrap());
        assert_ne!(twice[0], twice[1]);
    }

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect()
    }

    /// Made as LiveKit's web client does it (`deriveKeys` and
    /// `encodeFunction`, with its `processNALUsForEncryption` and
    /// `writeRbsp`).
    #[test]
    fn livekits_own_frames_open() {
        let mut keys = Keys::default();
        let secret: Vec<u8> = (0..32).collect();
        keys.set("ann", 5, &secret);
        let sound = "f876561c824fa64b9066406b6225146341dfa1600530b95fbb24844c1a4aaeee\
                     831cf40001e240000003c0000003730c05";
        // With a few zeros in what is encrypted.
        let h264 = "000000016742c00c0000000165b88a94af48038a5ccbd5a8c701656c1c9b1d1e\
                    94a18b29fa37f47a0fa4c801e2400000030003c000000300010c05";
        let vp9 = "78b4546f1f9024aeb9dafac4912344cb61528adc7b523a3789b901e240000000\
                   03c0000000010c05";
        let picture = [
            &b"\0\0\0\x01\x67\x42\xc0\x0c\0\0\0\x01\x65\xb8pixels"[..],
            b"\0\0\0\x01\x65\x01\x02",
        ];
        for (codec, locked, frame) in [
            (Codec::Opus, sound, b"\xf8hello from livekit".to_vec()),
            (Codec::H264, h264, picture.concat()),
            (Codec::Vp9, vp9, b"\x82\x49\x83\x42pixels".to_vec()),
        ] {
            let open = keys.unlock("ann", codec, &bytes(locked));
            assert_eq!(open, Some(frame), "{codec:?}");
        }
    }
}

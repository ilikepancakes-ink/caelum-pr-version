// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! BlurHash (<https://blurha.sh>): a picture's colours as a few waves, in a
//! text short enough to go with a message. It stands for the picture until
//! that is there.

use std::f32::consts::PI;

use image::{Rgba, RgbaImage};

const DIGITS: &[u8; 83] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz#$%*+,-.:;=?@[]^_{|}~";
/// The most waves a hash has each way.
const MOST: usize = 9;
/// The waves along the longer and the shorter side of the hashes made here.
const WAVES: (usize, usize) = (4, 3);

/// The hash of a picture, which is best a small copy: every pixel counts for
/// each of the waves. `None` for an empty one, and for a see-through one, as
/// a hash would fill it out to a box.
pub fn encode(picture: &RgbaImage) -> Option<String> {
    let (width, height) = picture.dimensions();
    if width == 0 || height == 0 || picture.pixels().any(|p| p.0[3] < u8::MAX) {
        return None;
    }
    let (across, down) = match width >= height {
        true => WAVES,
        false => (WAVES.1, WAVES.0),
    };
    let pixels: Vec<[f32; 3]> = picture
        .pixels()
        .map(|p| [linear(p.0[0]), linear(p.0[1]), linear(p.0[2])])
        .collect();
    let mut waves = Vec::with_capacity(across * down);
    for j in 0..down {
        for i in 0..across {
            let rows = pixels.chunks(width as usize).enumerate();
            let mut sum = [0.; 3];
            for (y, row) in rows {
                let vertical = wave(j, y, height);
                for (x, pixel) in row.iter().enumerate() {
                    let share = wave(i, x, width) * vertical;
                    for (sum, color) in sum.iter_mut().zip(pixel) {
                        *sum += share * color;
                    }
                }
            }
            let scale = if i + j == 0 { 1. } else { 2. } / (width * height) as f32;
            waves.push(sum.map(|c| c * scale));
        }
    }
    let mut hash = String::new();
    let mut put = |value: u32, digits: u32| {
        for place in (0..digits).rev() {
            let digit = value / 83u32.pow(place) % 83;
            hash.push(char::from(DIGITS[digit as usize]));
        }
    };
    put((across - 1 + (down - 1) * MOST) as u32, 1);
    let (average, waves) = waves.split_first()?;
    let strongest = waves
        .iter()
        .flatten()
        .fold(0f32, |most, c| most.max(c.abs()));
    let strength = (strongest * 166. - 0.5).floor().clamp(0., 82.);
    put(strength as u32, 1);
    let color = average.map(|c| u32::from(encoded(c)));
    put(color[0] << 16 | color[1] << 8 | color[2], 4);
    let most = (strength + 1.) / 166.;
    for color in waves {
        let level = |c: f32| {
            let c = c / most;
            (c.abs().sqrt().copysign(c) * 9. + 9.5)
                .floor()
                .clamp(0., 18.) as u32
        };
        put(
            level(color[0]) * 19 * 19 + level(color[1]) * 19 + level(color[2]),
            2,
        );
    }
    Some(hash)
}

/// The blurred picture of a hash, of this size. `None` for a text that is no
/// hash: they come from others.
pub fn decode(hash: &str, width: u32, height: u32) -> Option<RgbaImage> {
    let digits: Vec<u32> = hash
        .bytes()
        .take(MOST * MOST * 2 + 5)
        .map(|c| Some(DIGITS.iter().position(|d| *d == c)? as u32))
        .collect::<Option<_>>()?;
    let number = |digits: &[u32]| digits.iter().fold(0, |sum, digit| sum * 83 + digit);
    let (waves, rest) = digits.split_first()?;
    let (across, down) = (*waves as usize % MOST + 1, *waves as usize / MOST + 1);
    if down > MOST || digits.len() != 4 + 2 * across * down {
        return None;
    }
    let (strength, rest) = rest.split_first()?;
    let most = (strength + 1) as f32 / 166.;
    let (average, rest) = rest.split_at(4);
    let average = number(average);
    let average = [16, 8, 0].map(|shift| linear((average >> shift & 0xff) as u8));
    let colors: Vec<[f32; 3]> = std::iter::once(average)
        .chain(rest.as_chunks::<2>().0.iter().map(|digits| {
            let value = number(digits);
            [value / (19 * 19), value / 19 % 19, value % 19].map(|level| {
                let c = (level as f32 - 9.) / 9.;
                (c * c).copysign(c) * most
            })
        }))
        .collect();
    // The same for each row and column, so not worked out for each pixel.
    let shares = |count: usize, length: u32| -> Vec<Vec<f32>> {
        (0..length as usize)
            .map(|at| (0..count).map(|n| wave(n, at, length)).collect())
            .collect()
    };
    let (columns, rows) = (shares(across, width), shares(down, height));
    Some(RgbaImage::from_fn(width, height, |x, y| {
        let mut sum = [0.; 3];
        for (vertical, colors) in rows[y as usize].iter().zip(colors.chunks(across)) {
            for (horizontal, color) in columns[x as usize].iter().zip(colors) {
                for (sum, color) in sum.iter_mut().zip(color) {
                    *sum += color * horizontal * vertical;
                }
            }
        }
        let [r, g, b] = sum.map(encoded);
        Rgba([r, g, b, u8::MAX])
    }))
}

/// How much the `n`th wave counts at a place along a side.
fn wave(n: usize, at: usize, length: u32) -> f32 {
    (PI * n as f32 * at as f32 / length as f32).cos()
}

/// An sRGB value as light, from 0 to 1.
fn linear(value: u8) -> f32 {
    let v = f32::from(value) / 255.;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Light as an sRGB value.
fn encoded(light: f32) -> u8 {
    let v = light.clamp(0., 1.);
    let v = if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1. / 2.4) - 0.055
    };
    (v * 255. + 0.5) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red to blue from left to right, darker to the bottom.
    fn picture(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            let across = (x * 255 / width) as u8;
            let down = (y * 200 / height) as u8;
            Rgba([
                (255 - across).saturating_sub(down),
                40,
                across.saturating_sub(down),
                255,
            ])
        })
    }

    fn apart(a: [u8; 4], b: [u8; 4]) -> u8 {
        a.into_iter()
            .zip(b)
            .map(|(a, b)| a.abs_diff(b))
            .max()
            .unwrap()
    }

    #[test]
    fn a_hash_gives_back_the_colors_it_was_made_of() {
        for (width, height) in [(40, 30), (30, 40)] {
            let picture = picture(width, height);
            let hash = encode(&picture).unwrap();
            assert_eq!(hash.len(), 28);
            let blurred = decode(&hash, width, height).unwrap();
            for (x, y) in [(5, 5), (width - 6, 5), (width / 2, height / 2)] {
                // The waves are of light, so dark colours stray the most as
                // sRGB values.
                let light = |picture: &RgbaImage| picture.get_pixel(x, y).0.map(linear);
                let (a, b) = (light(&picture), light(&blurred));
                let far = a.iter().zip(b).any(|(a, b)| (a - b).abs() > 0.12);
                assert!(!far, "{x},{y}: {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn what_is_no_hash_is_refused() {
        let hash = "LEHV6nWB2yk8pyo0adR*.7kCMdnj";
        assert!(decode(hash, 8, 8).is_some());
        assert!(decode(&hash[1..], 8, 8).is_none());
        assert!(decode(&format!("{hash}00"), 8, 8).is_none());
        for broken in [
            "",
            "L",
            "0",
            "00",
            "~~~~~~",
            "LEHV6nWB2yk8pyo0adR*.7kCMdn\"",
            "é",
        ] {
            assert!(decode(broken, 8, 8).is_none(), "{broken}");
        }
        assert!(decode(&"~".repeat(5000), 8, 8).is_none());
        // One wave is a single color.
        let flat = decode("00OZZy", 4, 4).unwrap();
        assert!(flat.pixels().all(|p| p == flat.get_pixel(0, 0)));
    }

    #[test]
    fn see_through_pictures_have_none() {
        assert!(encode(&RgbaImage::from_pixel(4, 4, Rgba([9, 9, 9, 254]))).is_none());
        assert!(encode(&RgbaImage::new(0, 0)).is_none());
    }

    #[test]
    fn hashes_are_as_other_programs_make_them() {
        // From the `blurhash` Python package, for the same pixels.
        assert_eq!(
            encode(&picture(40, 30)).unwrap(),
            "LPAkwz|n,dw[]a;vw#sT$Awtjtju"
        );
        let blurred = decode("LEHV6nWB2yk8pyo0adR*.7kCMdnj", 8, 6).unwrap();
        for ((x, y), [r, g, b]) in [
            ((0, 0), [135, 164, 177]),
            ((5, 3), [153, 132, 118]),
            ((7, 5), [139, 143, 146]),
        ] {
            let pixel = blurred.get_pixel(x, y).0;
            assert!(apart(pixel, [r, g, b, 255]) <= 1, "{x},{y}: {pixel:?}");
        }
    }
}

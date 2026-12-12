// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Barcode decoding in WebAssembly, for browsers without a native
//! `BarcodeDetector` (Firefox, Safari).

use std::collections::HashSet;

use rxing::{BarcodeFormat, DecodeHints, helpers};

/// Grayscale from RGBA pixels (ITU-R BT.601 weights, integer math).
#[must_use]
pub fn luma(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks_exact(4)
        .map(|p| {
            let y = 299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2]);
            u8::try_from(y / 1000).unwrap_or(u8::MAX)
        })
        .collect()
}

/// The EAN or UPC code in a grayscale frame, if there is one.
#[must_use]
pub fn decode(luma: Vec<u8>, width: u32, height: u32) -> Option<String> {
    let mut hints = DecodeHints {
        PossibleFormats: Some(HashSet::from([
            BarcodeFormat::EAN_13,
            BarcodeFormat::EAN_8,
            BarcodeFormat::UPC_A,
            BarcodeFormat::UPC_E,
        ])),
        TryHarder: Some(true),
        ..DecodeHints::default()
    };
    helpers::detect_in_luma_with_hints(luma, width, height, None, &mut hints)
        .ok()
        .map(|r| r.getText().to_owned())
        .filter(|code| code.len() >= 8 && code.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders an EAN-13 code as a grayscale image, the way it is printed.
    fn ean13(code: &str, module: usize, height: usize) -> (Vec<u8>, u32, u32) {
        const L: [&str; 10] = [
            "0001101", "0011001", "0010011", "0111101", "0100011", "0110001", "0101111", "0111011",
            "0110111", "0001011",
        ];
        const G: [&str; 10] = [
            "0100111", "0110011", "0011011", "0100001", "0011101", "0111001", "0000101", "0010001",
            "0001001", "0010111",
        ];
        const PARITY: [&str; 10] = [
            "LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG", "LGGLLG", "LGGGLL", "LGLGLG",
            "LGLGGL", "LGGLGL",
        ];
        let d: Vec<usize> = code.bytes().map(|b| usize::from(b - b'0')).collect();
        let r = |n: usize| -> String {
            L[n].chars()
                .map(|c| if c == '0' { '1' } else { '0' })
                .collect()
        };
        let mut bits = String::from("101");
        for (i, p) in PARITY[d[0]].chars().enumerate() {
            bits += if p == 'L' { L[d[i + 1]] } else { G[d[i + 1]] };
        }
        bits += "01010";
        for &n in &d[7..13] {
            bits += &r(n);
        }
        bits += "101";

        let quiet = 12 * module;
        let width = bits.len() * module + 2 * quiet;
        let mut row = vec![255u8; width];
        for (i, b) in bits.chars().enumerate() {
            if b == '1' {
                for x in 0..module {
                    row[quiet + i * module + x] = 20;
                }
            }
        }
        let img = row.repeat(height);
        (
            img,
            u32::try_from(width).unwrap(),
            u32::try_from(height).unwrap(),
        )
    }

    #[test]
    fn decodes_ean13() {
        let (img, w, h) = ean13("4006381333931", 3, 80);
        assert_eq!(decode(img, w, h).as_deref(), Some("4006381333931"));
    }

    #[test]
    fn nothing_in_a_blank_frame() {
        assert_eq!(decode(vec![200; 320 * 240], 320, 240), None);
    }

    #[test]
    fn luma_weights() {
        assert_eq!(luma(&[255, 255, 255, 255, 0, 0, 0, 255]), vec![255, 0]);
    }
}

//! Colour settings for small panels, which show colours paler than a
//! computer screen does.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

/// Stronger colour of the same brightness (RGB565). Grey stays as it is.
pub fn vivid(c: u16) -> u16 {
    // All channels with 6 bits.
    let r = ((c >> 11) << 1 | c >> 15) as i32;
    let g = (c >> 5 & 0x3F) as i32;
    let b = ((c & 0x1F) << 1 | (c >> 4 & 1)) as i32;
    // Brightness (weights / 256), and 1 3/8 times the distance from it.
    let y = (77 * r + 150 * g + 29 * b + 128) >> 8;
    let far = |v: i32| (y + ((v - y) * 11 + 4) / 8).clamp(0, 63) as u16;
    far(r) >> 1 << 11 | far(g) << 5 | far(b) >> 1
}

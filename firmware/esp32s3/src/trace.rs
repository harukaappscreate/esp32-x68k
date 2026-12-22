//! How far the start-up got: on the panel, and in memory that survives a
//! reset, so that the next start can tell where this one ended.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! The panel shows, above the hint about the BOOT button, four numbers (hex):
//! starts since power on, reason of this reset, last step of the start before,
//! and the step reached now. Steps: see the calls of `step` in main.rs.

use crate::display::Lcd;

const MAGIC: u32 = 0x7472_6365;

/// Magic, starts, last step, line of a panic.
#[esp_hal::ram(unstable(rtc_fast, persistent))]
static mut TRACE: [u32; 4] = [0; 4];

fn at(i: usize) -> *mut u32 {
    unsafe { (core::ptr::addr_of_mut!(TRACE) as *mut u32).add(i) }
}

/// Count this start. Returns the starts since power on, the last step of the
/// one before (0 if this is the first), and the line of its panic (0: none).
pub fn begin() -> (u32, u32, u32) {
    unsafe {
        if at(0).read_volatile() != MAGIC {
            at(0).write_volatile(MAGIC);
            at(1).write_volatile(0);
            at(2).write_volatile(0);
            at(3).write_volatile(0);
        }
        let n = at(1).read_volatile().wrapping_add(1);
        at(1).write_volatile(n);
        let line = at(3).read_volatile();
        at(3).write_volatile(0);
        (n, at(2).read_volatile(), line)
    }
}

/// A panic on core `cpu`, in line `line` of some file.
pub fn panicked(cpu: u32, line: u32) {
    unsafe { at(3).write_volatile(line) };
    step(0xE0 | cpu);
}

pub fn step(n: u32) {
    unsafe { at(2).write_volatile(n) };
}

/// 3x5 dots per digit, the top row in the highest bits.
const DIGITS: [u16; 16] = [
    0b111_101_101_101_111, 0b010_110_010_010_111, 0b111_001_111_100_111, 0b111_001_111_001_111,
    0b101_101_111_001_001, 0b111_100_111_001_111, 0b111_100_111_101_111, 0b111_001_001_010_010,
    0b111_101_111_101_111, 0b111_101_111_001_111, 0b010_101_111_101_101, 0b110_101_110_101_110,
    0b111_100_100_100_111, 0b110_101_101_101_110, 0b111_100_111_100_111, 0b111_100_111_100_100,
];

/// Two hex digits, 28 x 20 dots.
pub fn show(lcd: &mut Lcd<'_>, x: usize, y: usize, n: u32, fg: u16, bg: u16) {
    for (k, d) in [n >> 4 & 15, n & 15].into_iter().enumerate() {
        let bits = DIGITS[d as usize];
        for i in 0..15 {
            let on = bits >> (14 - i) & 1 != 0;
            lcd.rect(x + k * 16 + i % 3 * 4, y + i / 3 * 4, 4, 4, if on { fg } else { bg });
        }
    }
}

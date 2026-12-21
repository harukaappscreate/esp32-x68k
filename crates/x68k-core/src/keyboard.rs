//! Keyboard: key codes travel to the MFP USART at 4800 bps.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! The MFP holds a single received byte, so codes are queued here and
//! handed over one at a time, no faster than the serial line would.

use crate::mfp::Mfp;
use alloc::collections::VecDeque;

/// One byte at 4800 bps (start + 8 data + stop) in CPU cycles.
const BYTE_CYCLES: u64 = 20_834;

#[derive(Clone)]
pub struct Keyboard {
    queue: VecDeque<u8>,
    next_ok: u64,
}

impl Keyboard {
    pub fn new() -> Self {
        Keyboard { queue: VecDeque::new(), next_ok: 0 }
    }

    /// Queue a key event: `code` is the X68000 scan code (1..=0x7F).
    pub fn key(&mut self, code: u8, pressed: bool) {
        if self.queue.len() < 256 {
            self.queue.push_back(if pressed { code & 0x7F } else { code | 0x80 });
        }
    }

    pub fn pending(&self) -> usize {
        self.queue.len()
    }

    pub fn next_event(&self, mfp: &Mfp) -> u64 {
        if !self.queue.is_empty() && mfp.rx_ready() {
            self.next_ok
        } else {
            u64::MAX
        }
    }

    pub fn due(&mut self, now: u64, mfp: &Mfp) -> Option<u8> {
        if self.queue.is_empty() || !mfp.rx_ready() || now < self.next_ok {
            return None;
        }
        self.next_ok = now + BYTE_CYCLES;
        self.queue.pop_front()
    }

    /// The CPU read the received byte.
    pub fn consumed(&mut self, _now: u64) {}
}

impl Default for Keyboard {
    fn default() -> Self {
        Self::new()
    }
}

/// X68000 scan codes for ASCII characters: (code, needs shift).
pub fn ascii_to_key(c: char) -> Option<(u8, bool)> {
    const ROW_DIGITS: &[u8; 10] = b"1234567890";
    if let Some(i) = ROW_DIGITS.iter().position(|&d| d as char == c) {
        return Some((0x02 + i as u8, false));
    }
    let lower = c.to_ascii_lowercase();
    const QWERTY: &[u8; 10] = b"qwertyuiop";
    const ASDF: &[u8; 9] = b"asdfghjkl";
    const ZXCV: &[u8; 7] = b"zxcvbnm";
    if c.is_ascii_alphabetic() {
        let shift = c.is_ascii_uppercase();
        if let Some(i) = QWERTY.iter().position(|&d| d as char == lower) {
            return Some((0x11 + i as u8, shift));
        }
        if let Some(i) = ASDF.iter().position(|&d| d as char == lower) {
            return Some((0x1E + i as u8, shift));
        }
        if let Some(i) = ZXCV.iter().position(|&d| d as char == lower) {
            return Some((0x2A + i as u8, shift));
        }
    }
    Some(match c {
        '\u{1b}' => (0x01, false),
        '-' => (0x0C, false),
        '=' => (0x0C, true),
        '^' => (0x0D, false),
        '~' => (0x0D, true),
        '\\' => (0x0E, false),
        '|' => (0x0E, true),
        '\u{8}' | '\u{7f}' => (0x0F, false),
        '\t' => (0x10, false),
        '@' => (0x1B, false),
        '`' => (0x1B, true),
        '[' => (0x1C, false),
        '{' => (0x1C, true),
        '\n' | '\r' => (0x1D, false),
        ';' => (0x27, false),
        '+' => (0x27, true),
        ':' => (0x28, false),
        '*' => (0x28, true),
        ']' => (0x29, false),
        '}' => (0x29, true),
        ',' => (0x31, false),
        '<' => (0x31, true),
        '.' => (0x32, false),
        '>' => (0x32, true),
        '/' => (0x33, false),
        '?' => (0x33, true),
        '_' => (0x34, true),
        ' ' => (0x35, false),
        '!' => (0x02, true),
        '"' => (0x03, true),
        '#' => (0x04, true),
        '$' => (0x05, true),
        '%' => (0x06, true),
        '&' => (0x07, true),
        '\'' => (0x08, true),
        '(' => (0x09, true),
        ')' => (0x0A, true),
        _ => return None,
    })
}

pub const KEY_SHIFT: u8 = 0x70;
pub const KEY_CTRL: u8 = 0x71;

//! Keyboard input from a terminal on the PC (USB serial, CDC).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Characters become X68000 key presses and releases. ESC [ A/B/C/D are the
//! cursor keys. Ctrl+] (0x1D) starts an emulator command (see `Command`).

use alloc::collections::VecDeque;

impl Default for Terminal {
    fn default() -> Self {
        Self::new()
    }
}
use x68k_core::host::KeyEvent;
use x68k_core::keyboard::{ascii_to_key, KEY_CTRL, KEY_SHIFT};

const KEY_ESC: u8 = 0x01;
const KEY_BS: u8 = 0x0F;
const KEY_RETURN: u8 = 0x1D;
const KEY_LEFT: u8 = 0x3B;
const KEY_UP: u8 = 0x3C;
const KEY_RIGHT: u8 = 0x3D;
const KEY_DOWN: u8 = 0x3E;
const KEY_BREAK: u8 = 0x61;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    /// Ctrl+] v : switch Fit / Crop view.
    ToggleView,
    /// Ctrl+] h j k l : move the Crop window.
    Pan(i32, i32),
    /// Ctrl+] t : print the text screen to the terminal.
    DumpText,
    /// Ctrl+] s : print speed and state.
    Stats,
    /// Ctrl+] p : toggle 10 MHz real-time speed cap vs full speed.
    TogglePace,
    /// Ctrl+] o : turn the panel by 180 degrees.
    Rotate,
    /// Ctrl+] r : reset the X68000.
    Reset,
    /// Ctrl+] b : reboot ESP32-S3 into ROM download mode for flashing.
    Bootloader,
    /// Ctrl+] a : toggle 500 Hz USB audio test tone.
    TestTone,
    /// Ctrl+] ? : help.
    Help,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Normal,
    Esc,
    Csi,
    Cmd,
}

pub struct Terminal {
    state: State,
    last_cr: bool,
    pub keys: VecDeque<KeyEvent>,
    pub commands: VecDeque<Command>,
}

impl Terminal {
    pub fn new() -> Self {
        Terminal { state: State::Normal, last_cr: false, keys: VecDeque::new(), commands: VecDeque::new() }
    }

    fn tap(&mut self, code: u8, shift: bool, ctrl: bool) {
        if self.keys.len() > 512 {
            return;
        }
        let mods = [(ctrl, KEY_CTRL), (shift, KEY_SHIFT)];
        for (on, k) in mods {
            if on {
                self.keys.push_back(KeyEvent { code: k, pressed: true });
            }
        }
        self.keys.push_back(KeyEvent { code, pressed: true });
        self.keys.push_back(KeyEvent { code, pressed: false });
        for (on, k) in mods.iter().rev() {
            if *on {
                self.keys.push_back(KeyEvent { code: *k, pressed: false });
            }
        }
    }

    /// An ESC that was not followed by '[' is the ESC key.
    pub fn flush_escape(&mut self) {
        if self.state == State::Esc {
            self.tap(KEY_ESC, false, false);
            self.state = State::Normal;
        }
    }

    pub fn feed(&mut self, b: u8) {
        match self.state {
            State::Cmd => {
                self.state = State::Normal;
                let c = match b {
                    b'v' => Command::ToggleView,
                    b'h' => Command::Pan(-64, 0),
                    b'l' => Command::Pan(64, 0),
                    b'k' => Command::Pan(0, -48),
                    b'j' => Command::Pan(0, 48),
                    b't' => Command::DumpText,
                    b's' => Command::Stats,
                    b'p' => Command::TogglePace,
                    b'o' => Command::Rotate,
                    b'r' => Command::Reset,
                    b'b' => Command::Bootloader,
                    b'a' => Command::TestTone,
                    _ => Command::Help,
                };
                self.commands.push_back(c);
                return;
            }
            State::Esc => {
                if b == b'[' {
                    self.state = State::Csi;
                    return;
                }
                self.tap(KEY_ESC, false, false);
                self.state = State::Normal;
            }
            State::Csi => {
                if (0x40..=0x7E).contains(&b) {
                    self.state = State::Normal;
                    match b {
                        b'A' => self.tap(KEY_UP, false, false),
                        b'B' => self.tap(KEY_DOWN, false, false),
                        b'C' => self.tap(KEY_RIGHT, false, false),
                        b'D' => self.tap(KEY_LEFT, false, false),
                        _ => {}
                    }
                }
                return;
            }
            State::Normal => {}
        }
        let was_cr = self.last_cr;
        self.last_cr = b == b'\r';
        match b {
            0x1D => self.state = State::Cmd,
            0x1B => self.state = State::Esc,
            b'\r' => self.tap(KEY_RETURN, false, false),
            b'\n' => {
                if !was_cr {
                    self.tap(KEY_RETURN, false, false);
                }
            }
            0x08 | 0x7F => self.tap(KEY_BS, false, false),
            b'\t' => self.tap(0x10, false, false),
            0x03 => self.tap(KEY_BREAK, false, false),
            0x01..=0x1A => {
                // Ctrl + letter.
                if let Some((code, _)) = ascii_to_key((b'a' + b - 1) as char) {
                    self.tap(code, false, true);
                }
            }
            _ => {
                if let Some((code, shift)) = ascii_to_key(b as char) {
                    self.tap(code, shift, false);
                }
            }
        }
    }
}

pub const HELP: &str = "\r\n\
X68000 on ESP32-S3: type here to use the X68000 keyboard.\r\n\
Ctrl+] then: v view fit/crop, h/j/k/l move the crop window, t text screen,\r\n\
             s stats, p pace 10MHz/max, o rotate the panel, r reset, b bootloader, a audio tone, ? this help\r\n";

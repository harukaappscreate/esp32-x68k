//! Keyboard input from a terminal on the PC (USB serial, CDC).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Characters become X68000 key presses and releases. ESC [ A/B/C/D are the
//! cursor keys. Ctrl+] (0x1D) starts an emulator command (see `Command`).
//!
//! The browser page (web/pad.html) also sends 5-byte packets that start with
//! RS (0x1E), which no terminal key produces by itself:
//!
//! - `RS J p h h`: joystick port `p` ('1' or '2'), pressed buttons as two
//!   hex digits (`x68k_core::misc::JOY_*` bits, 1 = pressed). The whole
//!   state is sent on every change and repeated about every 100 ms.
//! - `RS K h h s`: X68000 key `hh` (scan code, hex), `s` = '1' pressed or
//!   '0' released. Unlike typed characters, a key can be held.
//! - `RS V c s 0`: the moving picture (`crate::scene`). `c` = '1' send it
//!   (repeated every second, it stops when that is missing), '2' the same and
//!   start afresh (the page has lost something), '0' stop. `s` = '1' send the
//!   sound, too.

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
    /// Ctrl+] c : next colour setting of the panel.
    Tone,
    /// Ctrl+] n : put in the next floppy image and reset the X68000.
    NextDisk,
    /// Ctrl+] w : write changes of the floppies into their files.
    SaveDisks,
    /// Ctrl+] u : become a USB drive that holds the files.
    UsbDrive,
    /// Ctrl+] ? : help.
    Help,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Normal,
    Esc,
    Csi,
    Cmd,
    /// Inside a packet: number of bytes collected so far.
    Packet(u8),
}

pub struct Terminal {
    state: State,
    last_cr: bool,
    packet: [u8; 4],
    /// Current joystick state and every button seen since `take_joy`.
    joy: [u8; 2],
    joy_seen: [u8; 2],
    /// Keys held down by `K` packets, one bit per scan code.
    held: u128,
    /// Joystick packets received (wraps); lets the host notice silence.
    pub joy_packets: u32,
    /// Pictures are wanted, and the packets that said so (wraps).
    pub video: bool,
    pub video_packets: u32,
    /// The sound is wanted as well.
    pub video_sound: bool,
    /// The page has lost something: send everything again.
    pub video_afresh: bool,
    /// Set when something other than a packet arrives (a person typing).
    pub typed: bool,
    pub keys: VecDeque<KeyEvent>,
    pub commands: VecDeque<Command>,
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|v| v as u8)
}

impl Terminal {
    pub fn new() -> Self {
        Terminal {
            state: State::Normal,
            last_cr: false,
            packet: [0; 4],
            joy: [0; 2],
            joy_seen: [0; 2],
            held: 0,
            joy_packets: 0,
            video: false,
            video_packets: 0,
            video_sound: false,
            video_afresh: false,
            typed: false,
            keys: VecDeque::new(),
            commands: VecDeque::new(),
        }
    }

    /// Joystick states for the next frame. A button pressed and released
    /// since the last call still counts as pressed once.
    pub fn take_joy(&mut self) -> [u8; 2] {
        let out = [self.joy[0] | self.joy_seen[0], self.joy[1] | self.joy_seen[1]];
        self.joy_seen = [0; 2];
        out
    }

    /// Release every joystick button and every key held by a packet (the
    /// sender went away).
    pub fn release_all(&mut self) {
        self.joy = [0; 2];
        self.joy_seen = [0; 2];
        for code in 1..0x80u8 {
            if self.held >> code & 1 != 0 {
                self.keys.push_back(KeyEvent { code, pressed: false });
            }
        }
        self.held = 0;
    }

    fn end_packet(&mut self) {
        let [kind, a, b, c] = self.packet;
        match kind {
            b'J' => {
                if let (b'1' | b'2', Some(hi), Some(lo)) = (a, hex(b), hex(c)) {
                    let port = (a - b'1') as usize;
                    self.joy[port] = hi << 4 | lo;
                    self.joy_seen[port] |= self.joy[port];
                    self.joy_packets = self.joy_packets.wrapping_add(1);
                }
            }
            b'V' => {
                match a {
                    b'0' => self.video = false,
                    b'1' => self.video = true,
                    b'2' => (self.video, self.video_afresh) = (true, true),
                    _ => return,
                }
                self.video_sound = b == b'1';
                self.video_packets = self.video_packets.wrapping_add(1);
            }
            b'K' => {
                if let (Some(hi), Some(lo), b'0' | b'1') = (hex(a), hex(b), c) {
                    let code = hi << 4 | lo;
                    if (1..0x80).contains(&code) && self.keys.len() <= 512 {
                        let pressed = c == b'1';
                        if pressed {
                            self.held |= 1 << code;
                        } else {
                            self.held &= !(1 << code);
                        }
                        self.keys.push_back(KeyEvent { code, pressed });
                    }
                }
            }
            _ => {}
        }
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
        // A packet may start at any time, also after a cut-off one.
        if b == 0x1E {
            self.flush_escape();
            self.state = State::Packet(0);
            return;
        }
        if let State::Packet(n) = self.state {
            self.packet[n as usize] = b;
            self.state = State::Packet(n + 1);
            if n == 3 {
                self.state = State::Normal;
                self.end_packet();
            }
            return;
        }
        self.typed = true;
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
                    b'c' => Command::Tone,
                    b'n' => Command::NextDisk,
                    b'w' => Command::SaveDisks,
                    b'u' => Command::UsbDrive,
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
            State::Normal | State::Packet(_) => {}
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
             s stats, p pace 10MHz/max, o rotate the panel, c colours, a audio tone,\r\n\
             n next floppy and reset, w save floppy changes, u USB drive, r reset,\r\n\
             b bootloader, ? this help\r\n";

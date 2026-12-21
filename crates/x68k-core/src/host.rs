//! Interfaces to the machine-dependent parts (implemented by each host:
//! the PC frontend, the ESP32-S3 firmware).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! The core never calls the host on its own; the host drives the machine
//! frame by frame and moves data across these traits:
//!
//! - [`Display`]: receives rendered lines (RGB565).
//! - [`AudioOut`]: receives PCM samples (stage 4).
//! - [`Input`]: supplies key events.
//! - [`crate::disk::DiskImage`]: storage for floppy images.

use crate::machine::Machine;
use crate::render;
use alloc::vec;

/// Receives the picture. Lines are RGB565, `width` dots long.
pub trait Display {
    /// Called once per frame before the lines, with the X68000 screen size.
    fn begin_frame(&mut self, width: u32, height: u32);
    /// Is line `y` of the X68000 screen needed? (Lets a small screen skip
    /// lines it does not show.)
    fn wants_line(&self, _y: u32) -> bool {
        true
    }
    fn line(&mut self, y: u32, pixels: &[u16]);
    fn end_frame(&mut self);
}

/// Receives sound (signed 16-bit stereo, interleaved). Stage 4.
pub trait AudioOut {
    fn samples(&mut self, data: &[i16]);
}

/// A key event: X68000 scan code and press/release.
#[derive(Clone, Copy, Debug)]
pub struct KeyEvent {
    pub code: u8,
    pub pressed: bool,
}

/// Supplies input events.
pub trait Input {
    fn poll(&mut self) -> Option<KeyEvent>;
}

/// Send the current screen to `display`, line by line.
pub fn present(m: &Machine, display: &mut dyn Display) {
    let (w, h) = render::screen_size(&m.bus);
    display.begin_frame(w, h);
    let mut line = vec![0u16; w as usize];
    for y in 0..h {
        if display.wants_line(y) {
            render::render_line(&m.bus, y, &mut line);
            display.line(y, &line);
        }
    }
    display.end_frame();
}

/// Move pending input events into the machine.
pub fn feed_input(m: &mut Machine, input: &mut dyn Input) {
    while let Some(e) = input.poll() {
        m.key(e.code, e.pressed);
    }
}

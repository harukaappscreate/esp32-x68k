//! Copyright (c) 2026 haruka_apps. MIT License.

use flashfs::{Extent, File, Storage};
use std::cell::RefCell;
use std::rc::Rc;
use x68k_core::disk::DiskImage;
use x68k_frontend::cowdisk::CowDisk;
use x68k_frontend::floppies::sorted;
use x68k_frontend::scale::{fit_row_with, max565, View};
use x68k_frontend::terminal::{Command, Terminal};
use x68k_frontend::tone::vivid;

fn events(t: &mut Terminal) -> Vec<(u8, bool)> {
    t.keys.drain(..).map(|k| (k.code, k.pressed)).collect()
}

#[test]
fn typing_becomes_key_presses() {
    let mut t = Terminal::new();
    for b in b"di\r\n" {
        t.feed(*b);
    }
    // d, i, Return once for CR LF.
    assert_eq!(events(&mut t), [(0x20, true), (0x20, false), (0x18, true), (0x18, false), (0x1D, true), (0x1D, false)]);
    t.feed(b'A');
    assert_eq!(events(&mut t), [(0x70, true), (0x1E, true), (0x1E, false), (0x70, false)]);
    t.feed(0x03);
    assert_eq!(events(&mut t), [(0x61, true), (0x61, false)], "Ctrl+C is BREAK");
    t.feed(0x01);
    assert_eq!(events(&mut t), [(0x71, true), (0x1E, true), (0x1E, false), (0x71, false)], "Ctrl+A");
}

#[test]
fn escape_sequences_and_commands() {
    let mut t = Terminal::new();
    for b in b"\x1b[A\x1b[D" {
        t.feed(*b);
    }
    assert_eq!(events(&mut t), [(0x3C, true), (0x3C, false), (0x3B, true), (0x3B, false)]);
    // A lone ESC becomes the ESC key once the line is quiet.
    t.feed(0x1B);
    assert!(t.keys.is_empty());
    t.flush_escape();
    assert_eq!(events(&mut t), [(0x01, true), (0x01, false)]);
    for b in [0x1D, b't', 0x1D, b'v', 0x1D, b'j', 0x1D, b'p', 0x1D, b'b', 0x1D, b'a'] {
        t.feed(b);
    }
    let cmds: Vec<_> = t.commands.drain(..).collect();
    assert_eq!(
        cmds,
        [
            Command::DumpText,
            Command::ToggleView,
            Command::Pan(0, 48),
            Command::TogglePace,
            Command::Bootloader,
            Command::TestTone
        ]
    );
    assert!(t.keys.is_empty(), "commands are not typed");
}

#[test]
fn fit_keeps_thin_strokes() {
    // A 768-dot line with one white dot at x = 500; 320 panel dots.
    let mut scratch = vec![0u16; 1024];
    let mut out = vec![0u16; 320];
    fit_row_with(10, 768, 512, 240, &mut scratch, &mut out, |_, buf| {
        buf.fill(0);
        buf[500] = 0xFFFF;
    });
    let lit: Vec<usize> = out.iter().enumerate().filter(|(_, &c)| c != 0).map(|(i, _)| i).collect();
    assert_eq!(lit, [500 * 320 / 768]);
    // Rows: panel row y samples source rows inside [y*512/240, (y+1)*512/240).
    let mut seen = vec![];
    fit_row_with(1, 768, 512, 240, &mut scratch, &mut out, |sy, buf| {
        seen.push(sy);
        buf.fill(0);
    });
    assert_eq!(seen, [2, 3]);
    assert_eq!(max565(0xF800, 0x07FF), 0xFFFF);
}

#[test]
fn crop_window_stays_on_screen() {
    let v = View::Crop { x: 0, y: 0 };
    assert_eq!(v.pan(-64, -48, (768, 512), (320, 240)), View::Crop { x: 0, y: 0 });
    assert_eq!(v.pan(1000, 1000, (768, 512), (320, 240)), View::Crop { x: 448, y: 272 });
    assert_eq!(View::Fit.pan(64, 0, (768, 512), (320, 240)), View::Fit);

    // Switching from 768x512 (Crop { x: 0, y: 272 }) to 256x256 must clamp instead of going black.
    use x68k_frontend::scale::panel_row_with;
    let mut scratch = vec![0u16; 1024];
    let mut out = vec![0u16; 320];
    panel_row_with(256, 256, View::Crop { x: 0, y: 272 }, 0, 240, &mut scratch, &mut out, |sy, x0, dst| {
        assert_eq!(x0, 0);
        assert_eq!(sy, 16); // clamped y_off = 256 - 240 = 16
        dst.fill(0x1234);
    });
    assert!(out[..256].iter().all(|&c| c == 0x1234));
    assert!(out[256..].iter().all(|&c| c == 0));
}

struct Mem(Vec<u8>, usize);
impl Storage for Mem {
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool {
        self.1 += 1;
        buf.copy_from_slice(&self.0[offset as usize..offset as usize + buf.len()]);
        true
    }
    /// Refuses the last KB.
    fn write(&mut self, offset: u32, data: &[u8]) -> bool {
        let end = offset as usize + data.len();
        if end > self.0.len() - 1024 {
            return false;
        }
        self.0[offset as usize..end].copy_from_slice(data);
        true
    }
}

#[test]
fn cow_disk_keeps_writes_in_ram() {
    let base: Vec<u8> = (0..8192u32).map(|i| i as u8).collect();
    // The file lives at offset 4096 of the storage, in two extents.
    let mut store = vec![0xEEu8; 4096];
    store.extend_from_slice(&base[..5000]);
    store.extend_from_slice(&[0xEE; 100]);
    store.extend_from_slice(&base[5000..]);
    let file =
        File { size: 8192, extents: vec![Extent { offset: 4096, len: 5000 }, Extent { offset: 9196, len: 3192 }] };
    let storage = Rc::new(RefCell::new(Mem(store.clone(), 0)));
    let mut d = CowDisk::new(storage.clone(), file);
    let mut buf = vec![0u8; 8192];
    assert!(d.read(0, &mut buf));
    assert_eq!(buf, base);
    assert!(d.write(1000, &[0xAA; 2000]));
    assert!(d.read(0, &mut buf));
    let mut want = base.clone();
    want[1000..3000].fill(0xAA);
    assert_eq!(buf, want);
    assert_eq!(d.dirty_blocks(), 3, "bytes 1000..3000 touch blocks 0, 1 and 2");
    assert_eq!(storage.borrow().0, store, "flash is never written");
    assert!(!d.write(8000, &[0; 300]), "past the end");
    // Saving writes the file and nothing around it.
    assert_eq!(d.unsaved(), 3 * 1024);
    assert!(d.write(5500, &[0xBB; 100]));
    want[5500..5600].fill(0xBB);
    assert!(d.save());
    assert_eq!((d.unsaved(), d.dirty_blocks()), (0, 0));
    assert!(d.read(0, &mut buf));
    assert_eq!(buf, want);
    let now = storage.borrow().0.clone();
    assert_eq!(now[4096..9096], want[..5000]);
    assert_eq!(now[9196..], want[5000..]);
    assert!(now[..4096] == store[..4096] && now[9096..9196] == store[9096..9196]);
    // What cannot be saved is not lost.
    assert!(d.write(100, &[1]) && d.write(8191, &[2]));
    assert!(!d.save());
    assert_eq!(d.unsaved(), 1024);
    want[100] = 1;
    want[8191] = 2;
    assert!(d.read(0, &mut buf));
    assert_eq!(buf, want);
}

#[test]
fn floppies_are_found_by_name() {
    let names = ["b.XDF", "IPLROM.DAT", "a.dim", "._a.dim", "C.xdf.txt", "xdf", "ゲーム.Xdf", "A2.XDF", ".xdf"];
    assert_eq!(sorted(names.into_iter()), ["a.dim", "A2.XDF", "b.XDF", "ゲーム.Xdf"]);
}

#[test]
fn vivid_colours_keep_their_brightness() {
    for v in 0..32u16 {
        let grey = v << 11 | (v << 1 | v >> 4) << 5 | v;
        assert_eq!(vivid(grey), grey);
    }
    // A dull red gets redder, the full one stays.
    assert_eq!(vivid(0xF800), 0xF800);
    let (dull, new) = (0xA28A, vivid(0xA28A));
    assert!(new >> 11 > dull >> 11 && (new >> 5 & 63) < (dull >> 5 & 63) && new & 31 < dull & 31, "{new:04X}");
    for c in 0..=0xFFFFu16 {
        let y = |c: u16| (c >> 11) as i32 * 2 * 77 + (c >> 5 & 63) as i32 * 150 + (c & 31) as i32 * 2 * 29;
        let max = |c: u16| [(c >> 11) * 2, c >> 5 & 63, (c & 31) * 2].into_iter().max().unwrap();
        // Only colours at the limit get darker or brighter.
        if max(vivid(c)) < 60 && [(vivid(c) >> 11), vivid(c) >> 5 & 63, vivid(c) & 31].iter().all(|&v| v > 0) {
            assert!((y(vivid(c)) - y(c)).abs() < 256 * 4, "{c:04X}");
        }
    }
}

#[test]
fn commands() {
    let mut t = Terminal::new();
    feed(&mut t, b"\x1dc\x1dn\x1dw\x1du\x1dr\x1dz");
    use Command::*;
    assert!(t.commands.iter().eq(&[Tone, NextDisk, SaveDisks, UsbDrive, Reset, Help]));
    assert!(t.keys.is_empty());
}

fn feed(t: &mut Terminal, bytes: &[u8]) {
    for &b in bytes {
        t.feed(b);
    }
}

#[test]
fn joystick_packets() {
    let mut t = Terminal::new();
    feed(&mut t, b"\x1eJ129");
    assert_eq!(t.take_joy(), [0x29, 0], "up, right and A on port 1");
    assert_eq!(t.take_joy(), [0x29, 0], "held until the next packet");
    // Released and pressed again between two frames: both states count.
    feed(&mut t, b"\x1eJ100\x1eJ240\x1eJ200");
    assert_eq!(t.take_joy(), [0, 0x40], "a short tap is seen once");
    assert_eq!(t.take_joy(), [0, 0]);
    assert_eq!(t.joy_packets, 4);
    assert!(t.keys.is_empty() && t.commands.is_empty() && !t.typed, "packets are not typing");
    // Bad packets are ignored and do not leak characters.
    feed(&mut t, b"\x1eJ3FF\x1eJ1zz\x1eQ000");
    assert_eq!(t.take_joy(), [0, 0]);
    assert!(t.keys.is_empty());
    // A cut-off packet is dropped when the next one starts.
    feed(&mut t, b"\x1eJ1\x1eJ120");
    assert_eq!(t.take_joy(), [0x20, 0]);
    // Typing works as before right after a packet.
    feed(&mut t, b"a");
    assert_eq!(t.keys.len(), 2);
    assert!(t.typed);
}

#[test]
fn key_packets_hold_and_release() {
    let mut t = Terminal::new();
    feed(&mut t, b"\x1eK3C1\x1eK351\x1eK350");
    let got: Vec<(u8, bool)> = t.keys.drain(..).map(|k| (k.code, k.pressed)).collect();
    assert_eq!(got, [(0x3C, true), (0x35, true), (0x35, false)]);
    // The sender disappears: the held key is released.
    feed(&mut t, b"\x1eJ120");
    t.release_all();
    let got: Vec<(u8, bool)> = t.keys.drain(..).map(|k| (k.code, k.pressed)).collect();
    assert_eq!(got, [(0x3C, false)]);
    assert_eq!(t.take_joy(), [0, 0]);
    t.release_all();
    assert!(t.keys.is_empty());
    // Codes outside the X68000 keyboard are ignored.
    feed(&mut t, b"\x1eK001\x1eKFF1\x1eK35x");
    assert!(t.keys.is_empty());
}

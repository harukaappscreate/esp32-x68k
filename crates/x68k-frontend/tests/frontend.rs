//! Copyright (c) 2026 haruka_apps. MIT License.

use flashfs::{Extent, File, Storage};
use std::cell::RefCell;
use std::rc::Rc;
use x68k_core::disk::DiskImage;
use x68k_frontend::cowdisk::CowDisk;
use x68k_frontend::scale::{fit_row_with, max565, View};
use x68k_frontend::terminal::{Command, Terminal};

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
}

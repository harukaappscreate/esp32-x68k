//! Copyright (c) 2026 haruka_apps. MIT License.

use flashfs::{Extent, File, Storage};
use std::cell::RefCell;
use std::rc::Rc;
use x68k_core::disk::DiskImage;
use std::sync::Arc;
use m68k::Bus as _;
use x68k_core::bus::X68kBus;
use x68k_core::render::{self, SpriteList, VideoState};
use x68k_core::rtc::DateTime;
use x68k_frontend::capture::{unwire, Chunks, Pipe, PipeEnd, Sound, START, STOP};
use x68k_frontend::scene::{self, Scene, SceneSender};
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

/// The page's side: takes chunks apart and applies them.
struct Page {
    scene: Scene,
    serial: u8,
    frames: u32,
    ms: u32,
    left_out: u16,
    picture: Vec<u16>,
    size: (u32, u32),
}

impl Page {
    fn new() -> Self {
        Page { scene: Scene::new(), serial: 0, frames: 0, ms: 0, left_out: 0, picture: vec![], size: (0, 0) }
    }

    fn chunk(&mut self, sent: &[u8]) {
        let c = body(sent);
        assert_eq!(c[1], self.serial, "a chunk is missing");
        self.serial = self.serial.wrapping_add(1);
        if c[0] == b'E' {
            self.ms = u32::from_le_bytes(c[2..6].try_into().unwrap());
            self.left_out = u16::from_le_bytes([c[8], c[9]]);
            self.frames += 1;
            self.size = self.scene.draw(&mut self.picture);
        } else {
            assert!(self.scene.chunk(c[0], &c[2..]), "chunk {}", c[0] as char);
        }
    }

    /// Fetch up to `bytes` bytes of whole chunks.
    fn fetch(&mut self, from: &mut dyn Chunks, bytes: usize) {
        let mut left = bytes as i64;
        while left > 0 {
            let mut c = vec![0; from.start()];
            if c.is_empty() {
                return;
            }
            // In pieces, as USB does it.
            c.chunks_mut(64).for_each(|p| from.take(p));
            left -= c.len() as i64;
            self.chunk(&c);
        }
    }
}

/// The body of a chunk without the sum, after some checks.
fn body(sent: &[u8]) -> Vec<u8> {
    assert_eq!((sent[0], sent[sent.len() - 1]), (START, STOP));
    let sent = &sent[1..sent.len() - 1];
    // Nothing that a serial port could take for a command.
    assert!(sent.iter().all(|&b| b >= 0x20 && b != 0x7F && b != 0xFF));
    unwire(sent).expect("broken chunk")
}

/// The picture as the board's panel gets it.
fn picture(bus: &X68kBus) -> (Vec<u16>, (u32, u32)) {
    let v = VideoState::from_bus(bus);
    let mut pal = [0; 512];
    render::palette_to_rgb565(&v.vc_palette, &mut pal);
    let mut out = vec![0; (v.screen_w * v.screen_h) as usize];
    for (y, line) in out.chunks_mut(v.screen_w as usize).enumerate() {
        let sprites = SpriteList::from_state(&v, v.band_for_line(y as u32));
        let (t, g, p) = (bus.mem.tvram.as_ptr(), bus.mem.gvram.as_ptr(), bus.sprite.pcg.as_ptr());
        unsafe { render::render_span_volatile_fast(&v, &pal, &sprites, t, g, p, y as u32, 0, line) };
    }
    (out, (v.screen_w, v.screen_h))
}

/// For `Page::fetch`.
const ALL: usize = 1 << 30;

struct Rng(u32);

impl Rng {
    fn next(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 4) % below
    }
}

/// Everything a program can do to the screen, at random.
fn draw_something(bus: &mut X68kBus, r: &mut Rng) {
    let long = |bus: &mut X68kBus, a: u32, v: u32| {
        // As the CPU does it: at once if possible, else word by word.
        if !bus.try_write_long_io(a, v) {
            let _ = bus.write_word(a, (v >> 16) as u16);
            let _ = bus.write_word(a + 2, v as u16);
        }
    };
    let start = r.next(1 << 20) * 2;
    let (n, value) = (r.next(300) + 1, r.next(u32::MAX));
    match r.next(12) {
        0 => (0..n).for_each(|i| long(bus, 0xC00000 + (start + i * 4) % 0x1F_FFF8, value.rotate_left(i))),
        1 => (0..n).for_each(|i| { let _ = bus.write_word(0xC00000 + (start + i * 2) % 0x20_0000, value as u16 ^ i as u16); }),
        2 => (0..n).for_each(|i| { let _ = bus.write_byte(0xC00000 + (start + i) % 0x20_0000, i as u8); }),
        3 => (0..n).for_each(|i| long(bus, 0xE00000 + (start * 2 + i * 4) % 0x7_FFFC, value)),
        4 => (0..n).for_each(|i| { let _ = bus.write_word(0xE00000 + (start + i * 2) % 0x8_0000, value as u16); }),
        5 => (0..n).for_each(|i| { let _ = bus.write_byte(0xE00000 + (start + i) % 0x8_0000, (value >> 8) as u8); }),
        6 => (0..n * 4).for_each(|i| { let _ = bus.write_word(0xEB8000 + (start + i * 2) % 0x8000, value.rotate_left(i) as u16); }),
        7 => (0..n).for_each(|i| { let _ = bus.write_word(0xEB0000 + (start + i * 2) % 0x400, r.next(0x10000) as u16); }),
        8 => (0..n / 8).for_each(|i| { let _ = bus.write_word(0xE82000 + (start + i * 2) % 0x400, r.next(0x10000) as u16); }),
        // Scroll registers, BG and sprite control, order of the layers.
        9 => {
            let _ = bus.write_word(0xE80014 + r.next(10) * 2, r.next(0x200) as u16);
            let _ = bus.write_word(0xEB0800 + r.next(5) * 2, r.next(0x400) as u16);
            let _ = bus.write_word(0xE82500 + r.next(2) * 0x100, r.next(0x4000) as u16);
        }
        // Access modes of the memories (CRTC R20, R21, R23).
        10 => {
            let _ = bus.write_word(0xE80028, (r.next(5) << 8 | [0x10, 0x16, 0x11][r.next(3) as usize]) as u16);
            let _ = bus.write_word(0xE8002A, r.next(0x400) as u16);
            let _ = bus.write_word(0xE8002E, r.next(0x10000) as u16);
        }
        // Clear the graphics, copy lines of text.
        _ => {
            let _ = bus.write_word(0xE80480, 2);
            let _ = bus.write_word(0xE8002C, r.next(0x10000) as u16);
            let _ = bus.write_word(0xE80480, 8);
        }
    }
}

fn screen() -> X68kBus {
    let mut bus = X68kBus::new(1 << 20, &[0u8; 0x20000], None, DateTime::DEFAULT);
    // 256x256, everything visible.
    for (i, v) in [0x2D, 4, 6, 0x26, 0x103, 2, 0x10, 0x100].into_iter().enumerate() {
        let _ = bus.write_word(0xE80000 + i as u32 * 2, v);
    }
    let _ = bus.write_word(0xE80028, 0x110);
    let _ = bus.write_word(0xE82600, 0x7F);
    bus
}

/// After every frame the page has the same picture as the panel, whatever the
/// program does.
#[test]
fn the_page_draws_the_same_picture() {
    let mut bus = screen();
    let pipe = Arc::new(Pipe::new(scene::PIPE));
    let (mut send, mut end) = (SceneSender::new(pipe.clone()), PipeEnd(pipe));
    let (mut page, mut r) = (Page::new(), Rng(12345));
    let mut sizes = std::collections::HashSet::new();
    let (mut done, mut asked) = (0, 0);
    for t in 0..700u32 {
        for _ in 0..r.next(12) {
            draw_something(&mut bus, &mut r);
        }
        if t == 400 {
            send.renew();
        }
        asked += 1;
        let sent = send.frame(&mut bus, t * 18);
        done += sent as u32;
        page.fetch(&mut end, ALL);
        if sent {
            assert_eq!((page.frames, page.ms), (done, t * 18));
            let (want, size) = picture(&bus);
            assert_eq!(page.size, size);
            // A frame that did not want to wait any longer lacks something.
            if send.is_complete() {
                assert!(page.picture == want, "frame {t}");
            }
            sizes.insert(size);
        }
    }
    assert!(sizes.len() > 1 && done > 400, "{} of {} frames, sizes {:?}", done, asked, sizes);
    // Nothing happens any more: the rest arrives, then hardly any data.
    for t in 0..60 {
        send.frame(&mut bus, t);
        page.fetch(&mut end, ALL);
    }
    assert!(send.is_complete() && page.picture == picture(&bus).0);
    send.frame(&mut bus, 0);
    assert!(end.waiting() < 40, "{} bytes for a still picture", end.waiting());
}

/// A slow way to the computer: frames are left out, the others are right.
#[test]
fn a_slow_page_misses_frames_only() {
    let mut bus = screen();
    let pipe = Arc::new(Pipe::new(scene::PIPE));
    let (mut send, mut end) = (SceneSender::new(pipe.clone()), PipeEnd(pipe));
    let (mut page, mut r) = (Page::new(), Rng(99));
    let mut want = std::collections::VecDeque::new();
    let (mut asked, mut done, mut seen) = (0, 0, 0);
    for t in 0..1200u32 {
        for _ in 0..r.next(4) {
            draw_something(&mut bus, &mut r);
        }
        asked += 1;
        if send.frame(&mut bus, t) {
            want.push_back((t, send.is_complete(), picture(&bus).0));
            done += 1;
        }
        // Sometimes nothing is fetched for a while.
        let before = page.frames;
        if t % 200 < 150 {
            page.fetch(&mut end, 3000);
        }
        for _ in before..page.frames {
            let (t, complete, w) = want.pop_front().unwrap();
            if want.is_empty() || page.ms == t {
                assert_eq!(page.ms, t);
                assert!(!complete || page.picture == w, "frame {t}");
                seen += complete as u32;
            }
        }
    }
    assert!(done < asked && seen > 100, "{done} of {asked}, {seen} seen");
    assert!(page.left_out > 0);
}

#[test]
fn clearing_the_graphics_costs_little() {
    let mut bus = screen();
    let pipe = Arc::new(Pipe::new(scene::PIPE));
    let (mut send, mut end) = (SceneSender::new(pipe.clone()), PipeEnd(pipe));
    let mut page = Page::new();
    for t in 0..80u32 {
        // Clear all, then draw a box: every frame, as a 3D game would.
        let _ = bus.write_word(0xE8002A, 0x0F);
        let _ = bus.write_word(0xE80480, 2);
        for y in 0..60 {
            (0..30).for_each(|x| { let _ = bus.try_write_long_io(0xC00000 + (y + t) * 1024 + x * 4, 0x0011_0011); });
        }
        let sent = send.frame(&mut bus, t);
        assert!(end.waiting() < 4000, "{} bytes", end.waiting());
        page.fetch(&mut end, ALL);
        assert!(!sent || page.picture == picture(&bus).0, "frame {t}");
    }
    assert!(page.frames > 50);
}

#[test]
fn sound_arrives_in_order() {
    let mut snd = Sound::new(32000);
    let wave = |n: usize| [(n * 37) as i16, (n * 91 ^ 0x5555) as i16];
    let (mut n, mut got, mut serial) = (0, 0, 0u8);
    let mut gaps = 0;
    for t in 0..800 {
        // One millisecond at a time; nothing is sent for a while in between.
        let ms: Vec<i16> = (n..n + 32).flat_map(wave).collect();
        n += 32;
        snd.push(&ms, t);
        if (100..700).contains(&t) {
            continue;
        }
        while snd.waiting() > 0 {
            let mut c = vec![0; snd.start()];
            c.chunks_mut(64).for_each(|p| snd.take(p));
            let b = body(&c);
            assert_eq!((b[0], b[1]), (b'A', serial));
            serial = serial.wrapping_add(1);
            let first = u32::from_le_bytes(b[2..6].try_into().unwrap()) as usize;
            gaps += (first != got) as u32;
            assert!(first >= got && (first + Sound::SAMPLES) % 320 == 0);
            assert_eq!(u32::from_le_bytes(b[6..10].try_into().unwrap()) as usize, (first + Sound::SAMPLES) / 32 - 1);
            assert_eq!(u16::from_le_bytes([b[10], b[11]]), 32000);
            let want: Vec<u8> = (first..first + Sound::SAMPLES).flat_map(wave).flat_map(|v| v.to_le_bytes()).collect();
            assert!(b[12..] == want);
            got = first + Sound::SAMPLES;
        }
    }
    assert_eq!((got, gaps), (n, 1), "what does not fit is left out once");
    snd.push(&[1; 100], 0);
    snd.clear();
    assert_eq!(snd.start(), 0);
}

#[test]
fn picture_requests() {
    let mut t = Terminal::new();
    feed(&mut t, b"\x1eV100");
    assert!(t.video && t.video_packets == 1);
    feed(&mut t, b"\x1eVx00");
    assert!(t.video && t.video_packets == 1, "unknown");
    feed(&mut t, b"\x1eV200");
    assert!(t.video && t.video_afresh && t.video_packets == 2 && !t.video_sound);
    feed(&mut t, b"\x1eV110");
    assert!(t.video && t.video_sound);
    feed(&mut t, b"\x1eV000");
    assert!(!t.video && !t.typed && t.keys.is_empty() && t.commands.is_empty());
}

#[test]
fn broken_chunks_are_noticed() {
    let mut end = PipeEnd(Arc::new(Pipe::new(1024)));
    assert!(end.0.push(b"Mx some data, \x00\xFF\x20\x7F}\x5D and more"));
    assert!(!end.0.push(&[0; 1000]), "too much");
    let mut c = vec![0; end.start()];
    end.take(&mut c);
    assert_eq!(end.waiting(), 0);
    let good = c[1..c.len() - 1].to_vec();
    assert!(unwire(&good).is_some());
    for i in 0..good.len() {
        let mut lost = good.clone();
        lost.remove(i);
        assert!(unwire(&lost).is_none(), "byte {i} lost");
        let mut other = good.clone();
        other[i] ^= 0x04;
        assert!(unwire(&other).is_none(), "byte {i} changed");
    }
    assert!(unwire(b"").is_none() && unwire(b"}").is_none());
}

/// A program that draws one page while it shows the other: noticed, and what
/// is copied gives the same picture even after the page is empty.
#[test]
fn steady_picture_of_a_program_that_swaps_pages() {
    use m68k::Bus as _;
    use x68k_core::render::{render_frame, render_span_volatile, VideoState};
    use x68k_frontend::steady::Steady;

    let mut bus = x68k_core::bus::X68kBus::new(1 << 20, &[0u8; 0x20000], None, x68k_core::DateTime::DEFAULT);
    // 256 x 256 dots, 256 colours.
    for (i, v) in [0x2Du16, 4, 6, 0x26, 0x103, 2, 0x10, 0x100].into_iter().enumerate() {
        bus.write_word(0xE80000 + i as u32 * 2, v).unwrap();
    }
    bus.write_word(0xE80028, 0x110).unwrap();
    bus.write_word(0xE82500, 0x09E4).unwrap();
    for c in 0..256u32 {
        bus.write_word(0xE82000 + c * 2, (c * 259) as u16).unwrap();
        bus.write_word(0xE82200 + c * 2, (c * 771 + 5) as u16).unwrap();
    }
    let mut x = 1u32;
    let mut some = || {
        x = x.wrapping_mul(69069).wrapping_add(1);
        (x >> 16) as u16
    };
    for i in 0..0x80000u32 {
        bus.write_word(0xC00000 + i * 2, some() & some()).unwrap();
        if i < 0x40000 {
            bus.write_word(0xE00000 + i * 2, some()).unwrap();
        }
    }
    let mut steady = Steady::new();
    let mut pages = 0x63;
    let mut on = false;
    for t in 0..8u32 {
        // Scrolled as well, so that it goes over the edges.
        for (r, v) in [(10, 900 + t * 7), (11, 1000 + t), (12, 300 + t), (13, 400), (16, 511 - t), (17, 3)] {
            bus.write_word(0xE80000 + r * 2, v as u16).unwrap();
        }
        bus.write_word(0xE82600, pages).unwrap();
        let video = VideoState::from_bus(&bus);
        on = steady.look(&video, t * 60);
        assert_eq!(on, t > 0, "at {t}");
        let mut want = vec![];
        let (w, h) = render_frame(&bus, &mut want);
        unsafe { steady.copy(&video, bus.mem.gvram.as_ptr(), bus.mem.tvram.as_ptr(), bus.mem.written.as_ptr(), || {}) };
        // The program empties the page now.
        let gvram = std::mem::replace(&mut bus.mem.gvram, vec![0; 0x80000]);
        let mut line = vec![0; w as usize];
        for y in 0..h {
            unsafe {
                render_span_volatile(&video, steady.tvram(), steady.gvram(), bus.sprite.pcg.as_ptr(), y, 0, &mut line)
            };
            assert!(line == want[(y * w) as usize..][..w as usize], "line {y} at {t}");
        }
        bus.mem.gvram = gvram;
        pages ^= 0x0F;
    }
    assert!(on);
    // It stops, and that is noticed, too.
    let video = VideoState::from_bus(&bus);
    steady.look(&video, 1000);
    assert!(steady.look(&video, 3000));
    assert!(!steady.look(&video, 5000));
}

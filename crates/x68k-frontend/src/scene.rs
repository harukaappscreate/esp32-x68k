//! The X68000's screen for the computer: not the finished picture, but what
//! has changed in the video memories and registers since the last one.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Memories that are not on the screen are sent when they get there.
//!
//! A finished picture of 256x256 dots has 128 KB, and drawing it takes the
//! board 30 ms and more. What a game changes per frame is a few hundred bytes
//! up to some KB. The page (web/pad.html) keeps a copy of the memories
//! (`Scene`) and draws the picture with the same code as the board.
//!
//! The data goes in the chunks of `crate::capture`, with these kinds:
//!
//! - `B` begin afresh: all memories and registers count as 0. With the version
//!   of this format (u8, `FORMAT`); the page has to be of the same one
//! - `M` blocks of 256 bytes of memory: for each one its number (u16) and the
//!   codes. Blocks 0-2047 are GVRAM (as `x68k_core::bus` stores it), 2048-4095
//!   TVRAM, 4096-4223 PCG and BG tables. Bit 15 of the number: this block and
//!   the next n (one byte follows) are all 0. Codes: n < 128: n + 1 words
//!   follow; else the word that follows, n - 126 times
//! - `R` registers: number of the first one (u16), how many (u8), values
//!   (u16 each), and so on. Their numbers: see `Regs`
//! - `E` a frame is complete: milliseconds (u32), frame number, frames left
//!   out so far, transfers that got stuck so far (u16 each)

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Deref;

use crate::capture::{Pipe, HEAD};
use x68k_core::bus::{Written, X68kBus, GVRAM_SIZE, MAX_SPRITE_SPLITS, TVRAM_SIZE};
use x68k_core::render::{self, SpriteList, VideoState};

/// To be increased with every change of what is described above, here and in
/// web/pad.html.
pub const FORMAT: u8 = 1;

/// Bytes per block of memory.
const BLOCK: usize = 256;
const PCG_BLOCKS: usize = 128;
const BLOCKS: usize = Written::BLOCKS + PCG_BLOCKS;
/// Blocks that are all 0, following each other.
const ZEROS: u16 = 0x8000;

/// The registers, in one row.
struct Regs;

impl Regs {
    /// CRTC R00-R23, video controller R1 and R2, number of splits, width and
    /// height of the screen.
    const CRTC: usize = 0;
    const VC: usize = 24;
    const SPLITS: usize = 26;
    const SIZE: usize = 27;
    const PALETTE: usize = 32;
    const SPRITES: usize = Self::PALETTE + 512;
    const BG: usize = Self::SPRITES + 512;
    /// For each split of the screen: line, sprites, BG registers.
    const SPLIT: usize = Self::BG + 9;
    const PER_SPLIT: usize = 1 + 512 + 9;
    const ALL: usize = Self::SPLIT + MAX_SPRITE_SPLITS * Self::PER_SPLIT;
}

/// Data per chunk (codes for one more block may follow).
const CHUNK: usize = 1400;
/// Most bytes that the codes of a block take, with its number.
const MOST_PER_BLOCK: usize = 2 + BLOCK + 2;
/// With more than this on its way, a frame is left out: it would arrive late.
const BACKLOG: usize = 12 * 1024;
/// Room for the frames on their way.
pub const PIPE: usize = 128 * 1024;
/// Blocks of memory with something in them that are packed per frame at most;
/// the rest follows with the next frame.
const BLOCKS_PER_FRAME: usize = 96;
/// Blocks that are looked at per frame at most. Reading them all (1 MB) takes
/// the board 60 ms.
const LOOKS_PER_FRAME: usize = 256;
/// Frames that may wait for the rest of the memory. Then the picture is
/// shown as far as it got.
const PATIENCE: u32 = 6;

/// The side of the board. `P` is a reference to the pipe.
pub struct SceneSender<P> {
    pipe: P,
    regs: Vec<u16>,
    chunk: Vec<u8>,
    serial: u8,
    /// The computer knows nothing yet.
    afresh: bool,
    /// Not a single frame is complete since then.
    first: bool,
    /// The last frame had all changes of the memories in it.
    complete: bool,
    /// Where to go on looking for changed blocks.
    next: usize,
    /// Frames since the last complete one.
    waiting: u32,
    number: u16,
    left_out: u16,
    /// Transfers that got stuck; only passed on.
    pub stuck: u16,
}

impl<P: Deref<Target = Pipe>> SceneSender<P> {
    pub fn new(pipe: P) -> Self {
        SceneSender {
            pipe,
            regs: vec![0; Regs::ALL],
            chunk: Vec::with_capacity(HEAD + CHUNK + 1024),
            serial: 0,
            afresh: true,
            first: true,
            complete: false,
            next: 0,
            waiting: 0,
            number: 0,
            left_out: 0,
            stuck: 0,
        }
    }

    /// The computer has lost something: send everything again.
    pub fn renew(&mut self) {
        self.afresh = true;
    }

    /// Does the computer have all changes of the memories on the screen, up to
    /// the last frame?
    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// The screen after a frame. Returns whether it is on its way (else it is
    /// left out, or only a part of the changes was sent).
    pub fn frame(&mut self, bus: &mut X68kBus, ms: u32) -> bool {
        // Twice: every byte may take two characters.
        const ROOM: usize = 2 * (BLOCKS_PER_FRAME * MOST_PER_BLOCK + 2 * Regs::ALL) + 4096;
        const { assert!(PIPE > BACKLOG + ROOM) };
        if self.pipe.waiting() > BACKLOG {
            self.left_out = self.left_out.wrapping_add(1);
            return false;
        }
        self.chunk.clear();
        self.chunk.resize(HEAD, 0);
        if self.afresh {
            self.afresh = false;
            self.first = true;
            self.next = 0;
            self.regs.fill(0);
            bus.mem.written.set_all();
            bus.sprite.pcg_written.fill(Written::YES);
            self.chunk.push(FORMAT);
            self.finish(b'B');
        }
        self.complete = self.memory(bus);
        self.waiting += 1;
        if !self.complete && (self.first || self.waiting < PATIENCE) {
            return false;
        }
        self.registers(bus);
        self.first = false;
        self.waiting = 0;
        self.number = self.number.wrapping_add(1);
        self.chunk.extend_from_slice(&ms.to_le_bytes());
        for v in [self.number, self.left_out, self.stuck] {
            self.chunk.extend_from_slice(&v.to_le_bytes());
        }
        self.finish(b'E');
        true
    }

    /// Changed blocks. `true` if these were all.
    fn memory(&mut self, bus: &mut X68kBus) -> bool {
        let (mut left, mut looks, mut complete) = (BLOCKS_PER_FRAME, LOOKS_PER_FRAME, true);
        // The last blocks of this row that are all 0: first one and number.
        let mut zeros = (0u16, 0u16);
        // What is not on the screen now can wait: it is often a page that is
        // just being drawn.
        let shown = render::memories_shown(bus.crtc.regs[20], bus.vc.r2);
        let start = self.next;
        let mut i = 0;
        while i < BLOCKS {
            let mut n = if start + i < BLOCKS { start + i } else { start + i - BLOCKS };
            let part = match n {
                0..1024 => Some((shown[0], 1024)),
                1024..Written::TVRAM => Some((shown[1], Written::TVRAM)),
                Written::TVRAM..Written::BLOCKS => Some((shown[2], Written::BLOCKS)),
                _ => None,
            };
            if let Some((false, end)) = part {
                i += end - n;
                continue;
            }
            if n % 16 == 0 && n < Written::BLOCKS {
                let skip = bus.mem.written.quiet(n);
                i += skip;
                n += skip;
                if i >= BLOCKS {
                    break;
                }
            }
            i += 1;
            let flag = match n.checked_sub(Written::BLOCKS) {
                None => bus.mem.written.get(n),
                Some(k) => bus.sprite.pcg_written[k],
            };
            if flag == Written::NO {
                continue;
            }
            if left == 0 || looks == 0 {
                self.next = n;
                complete = false;
                break;
            }
            let block = match n.checked_sub(Written::BLOCKS) {
                None => {
                    bus.mem.written.take(n);
                    match n.checked_sub(Written::TVRAM) {
                        None => &bus.mem.gvram[n * BLOCK..][..BLOCK],
                        Some(k) => &bus.mem.tvram[k * BLOCK..][..BLOCK],
                    }
                }
                Some(k) => {
                    bus.sprite.pcg_written[k] = Written::NO;
                    &bus.sprite.pcg[k * BLOCK..][..BLOCK]
                }
            };
            looks -= (flag != Written::CLEARED) as usize;
            if flag == Written::CLEARED || block.iter().all(|&b| b == 0) {
                if zeros.1 > 0 && zeros.1 < 256 && n == (zeros.0 + zeros.1) as usize {
                    zeros.1 += 1;
                } else {
                    self.zeros(zeros);
                    zeros = (n as u16, 1);
                }
                continue;
            }
            left -= 1;
            self.chunk.extend_from_slice(&(n as u16).to_le_bytes());
            pack(block, &mut self.chunk);
            if self.chunk.len() >= HEAD + CHUNK {
                self.finish(b'M');
            }
        }
        self.zeros(zeros);
        if self.chunk.len() > HEAD {
            self.finish(b'M');
        }
        complete
    }

    fn zeros(&mut self, (first, n): (u16, u16)) {
        if n > 0 {
            self.chunk.extend_from_slice(&(first | ZEROS).to_le_bytes());
            self.chunk.push((n - 1) as u8);
            if self.chunk.len() >= HEAD + CHUNK {
                self.finish(b'M');
            }
        }
    }

    /// Changed registers.
    fn registers(&mut self, bus: &X68kBus) {
        let splits = (bus.sprite_split_count as usize).min(MAX_SPRITE_SPLITS);
        let (w, h) = render::screen_size(bus);
        self.compare(Regs::CRTC, &bus.crtc.regs);
        self.compare(Regs::VC, &[bus.vc.r1, bus.vc.r2, splits as u16, w as u16, h as u16]);
        self.compare(Regs::PALETTE, &bus.vc.palette[..512]);
        self.compare(Regs::SPRITES, &bus.sprite.regs[..512]);
        self.compare(Regs::BG, &bus.sprite.ctrl);
        for (i, s) in bus.sprite_splits[..splits].iter().enumerate() {
            let at = Regs::SPLIT + i * Regs::PER_SPLIT;
            self.compare(at, &[s.y]);
            self.compare(at + 1, &s.regs);
            self.compare(at + 513, &s.ctrl);
        }
        if self.chunk.len() > HEAD {
            self.finish(b'R');
        }
    }

    fn compare(&mut self, at: usize, new: &[u16]) {
        let mut i = 0;
        while i < new.len() {
            let old = &mut self.regs[at..at + new.len()];
            if new[i] == old[i] {
                i += 1;
                continue;
            }
            // Up to the next two that are as before.
            let mut end = i + 1;
            while end < new.len() && end - i < 255 && (new[end] != old[end] || end + 1 < new.len() && new[end + 1] != old[end + 1]) {
                end += 1;
            }
            self.chunk.extend_from_slice(&((at + i) as u16).to_le_bytes());
            self.chunk.push((end - i) as u8);
            for k in i..end {
                old[k] = new[k];
                self.chunk.extend_from_slice(&new[k].to_le_bytes());
            }
            i = end;
            if self.chunk.len() >= HEAD + CHUNK {
                self.finish(b'R');
            }
        }
    }

    fn finish(&mut self, kind: u8) {
        self.chunk[..HEAD].copy_from_slice(&[kind, self.serial]);
        if self.pipe.push(&self.chunk) {
            self.serial = self.serial.wrapping_add(1);
        } else {
            // Cannot happen (see `ROOM`); the page would miss it.
            self.afresh = true;
        }
        self.chunk.truncate(HEAD);
    }
}

/// The codes for a block.
fn pack(block: &[u8], out: &mut Vec<u8>) {
    let word = |i: usize| [block[2 * i], block[2 * i + 1]];
    const WORDS: usize = BLOCK / 2;
    let mut i = 0;
    while i < WORDS {
        let w = word(i);
        let mut end = i + 1;
        while end < WORDS && word(end) == w {
            end += 1;
        }
        if end - i > 1 {
            out.extend_from_slice(&[(end - i + 126) as u8, w[0], w[1]]);
            i = end;
            continue;
        }
        // Words up to the next pair of equal ones.
        while end < WORDS && (end + 1 == WORDS || word(end) != word(end + 1)) {
            end += 1;
        }
        out.push((end - i - 1) as u8);
        out.extend_from_slice(&block[2 * i..2 * end]);
        i = end;
    }
}

/// The side of the page: the copy of the video memories.
pub struct Scene {
    gvram: Box<[u8]>,
    tvram: Box<[u8]>,
    pcg: Box<[u8]>,
    regs: Vec<u16>,
    video: VideoState,
    /// Lines of TVRAM that have changed.
    lines: [bool; 1024],
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene {
    pub fn new() -> Self {
        Scene {
            gvram: vec![0; GVRAM_SIZE].into(),
            tvram: vec![0; TVRAM_SIZE].into(),
            pcg: vec![0; PCG_BLOCKS * BLOCK].into(),
            regs: vec![0; Regs::ALL],
            video: VideoState::blank(),
            lines: [false; 1024],
        }
    }

    /// Take the data of a chunk. `false` if it makes no sense.
    pub fn chunk(&mut self, kind: u8, data: &[u8]) -> bool {
        match kind {
            b'B' => {
                self.gvram.fill(0);
                self.tvram.fill(0);
                self.pcg.fill(0);
                self.regs.fill(0);
                self.lines = [true; 1024];
                true
            }
            b'M' => self.memory(data).is_some(),
            b'R' => self.registers(data).is_some(),
            _ => false,
        }
    }

    fn block(&mut self, n: usize) -> Option<&mut [u8]> {
        let (memory, k) = if n < Written::TVRAM {
            (&mut self.gvram, n)
        } else if n < Written::BLOCKS {
            let k = n - Written::TVRAM;
            self.lines[k * 2 & 1023] = true;
            self.lines[(k * 2 + 1) & 1023] = true;
            (&mut self.tvram, k)
        } else {
            (&mut self.pcg, n - Written::BLOCKS)
        };
        memory.get_mut(k * BLOCK..(k + 1) * BLOCK)
    }

    fn memory(&mut self, mut data: &[u8]) -> Option<()> {
        while let [a, b, rest @ ..] = data {
            data = rest;
            let n = u16::from_le_bytes([*a, *b]);
            if n & ZEROS != 0 {
                let (more, rest) = data.split_first()?;
                data = rest;
                for k in 0..=*more as usize {
                    self.block((n & !ZEROS) as usize + k)?.fill(0);
                }
                continue;
            }
            let block = self.block(n as usize)?;
            let mut at = 0;
            while at < BLOCK {
                let (&code, rest) = data.split_first()?;
                if code < 128 {
                    let len = 2 * (code as usize + 1);
                    block.get_mut(at..at + len)?.copy_from_slice(rest.get(..len)?);
                    data = &rest[len..];
                    at += len;
                } else {
                    let word = rest.get(..2)?;
                    let len = 2 * (code as usize - 126);
                    block.get_mut(at..at + len)?.chunks_exact_mut(2).for_each(|w| w.copy_from_slice(word));
                    data = &rest[2..];
                    at += len;
                }
            }
        }
        data.is_empty().then_some(())
    }

    fn registers(&mut self, mut data: &[u8]) -> Option<()> {
        while let [a, b, n, rest @ ..] = data {
            let (at, n) = (u16::from_le_bytes([*a, *b]) as usize, *n as usize);
            let to = self.regs.get_mut(at..at + n)?;
            for (r, v) in to.iter_mut().zip(rest.get(..2 * n)?.chunks_exact(2)) {
                *r = u16::from_le_bytes([v[0], v[1]]);
            }
            data = &rest[2 * n..];
        }
        data.is_empty().then_some(())
    }

    /// Draw the picture (RGB565, line after line). Returns its size.
    pub fn draw(&mut self, out: &mut Vec<u16>) -> (u32, u32) {
        let (r, v) = (&self.regs, &mut self.video);
        v.crtc_regs.copy_from_slice(&r[Regs::CRTC..Regs::CRTC + 24]);
        (v.vc_r1, v.vc_r2) = (r[Regs::VC], r[Regs::VC + 1]);
        v.vc_palette.copy_from_slice(&r[Regs::PALETTE..Regs::PALETTE + 512]);
        v.sprite_regs.copy_from_slice(&r[Regs::SPRITES..Regs::SPRITES + 512]);
        v.sprite_ctrl.copy_from_slice(&r[Regs::BG..Regs::BG + 9]);
        let splits = (r[Regs::SPLITS] as usize).min(MAX_SPRITE_SPLITS);
        v.sprite_split_count = splits as u8;
        for (s, r) in v.sprite_splits[..splits].iter_mut().zip(r[Regs::SPLIT..].chunks_exact(Regs::PER_SPLIT)) {
            s.y = r[0];
            s.regs.copy_from_slice(&r[1..513]);
            s.ctrl.copy_from_slice(&r[513..]);
        }
        (v.screen_w, v.screen_h) = ((r[Regs::SIZE] as u32).min(1024), (r[Regs::SIZE + 1] as u32).min(1024));
        for (y, changed) in self.lines.iter_mut().enumerate().filter(|(_, c)| **c) {
            *changed = false;
            let any = (0..4).any(|p| self.tvram[p * 0x20000 + y * 128..][..128].iter().any(|&b| b != 0));
            let bit = 1 << (y & 31);
            let bits = &mut v.tvram_nonempty[y >> 5];
            *bits = if any { *bits | bit } else { *bits & !bit };
        }
        let (w, h) = (v.screen_w, v.screen_h);
        out.resize((w * h) as usize, 0);
        let mut palette = [0; 512];
        render::palette_to_rgb565(&v.vc_palette, &mut palette);
        let mut band = 0;
        let mut sprites = SpriteList::from_state(v, 0);
        for (y, line) in out.chunks_exact_mut(w.max(1) as usize).enumerate() {
            let y = y as u32;
            while y >= v.split_y(band) {
                band += 1;
                sprites.load_state(v, band);
            }
            // SAFETY: the memories have their full size.
            unsafe {
                render::render_span_volatile_fast(
                    v, &palette, &sprites, self.tvram.as_ptr(), self.gvram.as_ptr(), self.pcg.as_ptr(), y, 0, line,
                )
            };
        }
        (w, h)
    }
}

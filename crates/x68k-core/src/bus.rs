//! X68000 memory map, I/O decode, interrupts and device events.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::adpcm::Adpcm;
use crate::crtc::{Crtc, CrtcAction};
use crate::dmac::{Dmac, DmacAction, CSR_ACT};
use crate::fdc::{Dma, DmaPort, Fdc};
use crate::keyboard::Keyboard;
use crate::mfp::Mfp;
use crate::misc::{Ioc, Ppi, Scc, Sprite, SysPort, VideoCtrl};
use crate::opm::Opm;
use crate::rtc::{DateTime, Rtc};
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use m68k::{BusError, IntAck};

/// Maximum mid-frame CRTC R09 sprite-table splits captured per frame (up to 13 bands).
pub const MAX_SPRITE_SPLITS: usize = 12;

#[derive(Clone)]
pub struct SpriteSplit {
    pub y: u16,
    /// Sprite registers and BG scroll/control used above line `y`.
    pub regs: [u16; 512],
    pub ctrl: [u16; 9],
}

impl SpriteSplit {
    pub fn empty() -> Self {
        Self { y: 0, regs: [0; 512], ctrl: [0; 9] }
    }
}

pub const IPLROM_SIZE: usize = 0x20000;
pub const CGROM_SIZE: usize = 0xC0000;
pub const SRAM_SIZE: usize = 0x4000;
pub const TVRAM_SIZE: usize = 0x80000;
/// GVRAM: 512 x 512 pixels of 16 bits, stored planar (low bytes `0..0x40000`,
/// high bytes `0x40000..0x80000`) so 256-color and 16-color scans touch half
/// as many PSRAM cache lines on ESP32-S3.
pub const GVRAM_WORDS: usize = 512 * 512;
pub const GVRAM_SIZE: usize = GVRAM_WORDS * 2;

/// Which blocks of 256 bytes of the video memories have been written to, for
/// whoever keeps a copy (`x68k_frontend::scene`): 2048 blocks of GVRAM, then
/// 2048 of TVRAM.
pub struct Written(Box<[u8; Written::BLOCKS]>);

impl Written {
    pub const BLOCKS: usize = 4096;
    /// First block of TVRAM.
    pub const TVRAM: usize = 2048;
    /// Not written to since `take`.
    pub const NO: u8 = 0;
    /// Something was written.
    pub const YES: u8 = 1;
    /// All of it was set to 0, and nothing written after that.
    pub const CLEARED: u8 = 2;
    /// Kept inside, together with `NO`: there may be something else than 0.
    const USED: u8 = 4;

    fn new() -> Self {
        Written(vec![Self::YES; Self::BLOCKS].into_boxed_slice().try_into().unwrap())
    }

    /// A byte at offset `o` in GVRAM.
    #[inline(always)]
    fn gvram(&mut self, o: usize) {
        self.0[(o >> 8) & 2047] = Self::YES;
    }

    /// A byte at offset `o` in TVRAM.
    #[inline(always)]
    fn tvram(&mut self, o: usize) {
        self.0[Self::TVRAM | (o >> 8) & 2047] = Self::YES;
    }

    /// Everything counts as written to.
    pub fn set_all(&mut self) {
        self.0.fill(Self::YES);
    }

    pub fn get(&self, block: usize) -> u8 {
        self.0[block & (Self::BLOCKS - 1)] & !Self::USED
    }

    /// How many blocks from `block` on (a multiple of 16) are `NO`, up to the
    /// end, counted in 16s.
    pub fn quiet(&self, block: usize) -> usize {
        self.0[block..].chunks_exact(16).take_while(|c| c.iter().fold(0, |a, b| a | b) & !Self::USED == Self::NO).count() * 16
    }

    /// What happened to a block since the last time.
    pub fn take(&mut self, block: usize) -> u8 {
        let state = &mut self.0[block & (Self::BLOCKS - 1)];
        let how = *state & !Self::USED;
        *state = if Self::all_zero(*state) { Self::NO } else { Self::USED };
        how
    }

    /// Is a block with this state (see `as_ptr`) known to hold only 0?
    #[inline(always)]
    pub fn all_zero(state: u8) -> bool {
        state & !Self::CLEARED == 0
    }

    /// The states of all blocks, for `all_zero`.
    pub fn as_ptr(&self) -> *const u8 {
        self.0.as_ptr()
    }
}

/// Memory arrays (large ones live in PSRAM on the ESP32).
pub struct Memory {
    pub ram: Vec<u8>,
    pub gvram: Vec<u8>,
    pub tvram: Vec<u8>,
    pub written: Written,
    /// Non-zero byte count per TVRAM row (1024 rows across all 4 planes, max 512).
    pub tvram_row_nz: Vec<u16>,
    pub sram: Vec<u8>,
    pub cgrom: Vec<u8>,
    pub iplrom: Vec<u8>,
}

impl Memory {
    #[inline(always)]
    pub fn gvram_word(&self, i: usize) -> u16 {
        (self.gvram[i] as u16) | ((self.gvram[0x40000 + i] as u16) << 8)
    }

    #[inline(always)]
    pub fn set_gvram_word(&mut self, i: usize, w: u16) {
        self.gvram[i] = w as u8;
        self.gvram[0x40000 + i] = (w >> 8) as u8;
        self.written.gvram(i);
        self.written.gvram(0x40000 + i);
    }

    #[inline(always)]
    pub fn set_tvram_byte(&mut self, o: usize, v: u8) {
        let old = self.tvram[o];
        if old != v {
            self.tvram[o] = v;
            self.written.tvram(o);
            let row = (o & 0x1FFFF) >> 7;
            if old == 0 {
                self.tvram_row_nz[row] += 1;
            } else if v == 0 {
                self.tvram_row_nz[row] -= 1;
            }
        }
    }

    /// Word at the even offset `o`, except the bits set in `keep`.
    #[inline(always)]
    fn set_tvram_word(&mut self, o: usize, v: u16, keep: u16) {
        if let Some(d) = self.tvram.get_mut(o..o + 2) {
            let old = [d[0], d[1]];
            let new = ((u16::from_be_bytes(old) & keep) | (v & !keep)).to_be_bytes();
            if old != new {
                d[0] = new[0];
                d[1] = new[1];
                self.written.tvram(o);
                self.count_tvram_row(o, &old, &new);
            }
        }
    }

    /// Long word at offset `o` (a multiple of 4, in an aligned `tvram`);
    /// `v` and `keep` are in memory order.
    #[inline(always)]
    fn set_tvram_long(&mut self, o: usize, v: u32, keep: u32) {
        if let Some(d) = self.tvram.get_mut(o..o + 4) {
            let p = d.as_mut_ptr() as *mut u32;
            debug_assert!(p.is_aligned());
            // SAFETY: 4 bytes inside `tvram`, aligned as the caller checks.
            let old = unsafe { p.read() };
            let new = (old & keep) | (v & !keep);
            if old != new {
                unsafe { p.write(new) };
                self.written.tvram(o);
                self.count_tvram_row(o, &old.to_ne_bytes(), &new.to_ne_bytes());
            }
        }
    }

    /// Update the number of non-zero bytes of the line of `o`.
    #[inline(always)]
    fn count_tvram_row(&mut self, o: usize, old: &[u8], new: &[u8]) {
        let count = |b: &[u8]| b.iter().map(|&b| (b != 0) as u16).sum::<u16>();
        if let Some(n) = self.tvram_row_nz.get_mut((o & 0x1FFFF) >> 7) {
            *n = n.wrapping_add(count(new)).wrapping_sub(count(old));
        }
    }

    pub fn recompute_tvram_row(&mut self, row: usize) {
        let r_off = (row & 1023) * 128;
        let mut cnt = 0u16;
        for p in 0..4 {
            let base = p * 0x20000 + r_off;
            for &b in &self.tvram[base..base + 128] {
                if b != 0 {
                    cnt += 1;
                }
            }
        }
        self.tvram_row_nz[row & 1023] = cnt;
    }

    pub fn rebuild_tvram_row_nz(&mut self) {
        for r in 0..1024 {
            self.recompute_tvram_row(r);
        }
    }
}

/// Statistics and debugging aids.
#[derive(Default)]
pub struct BusStats {
    pub bus_errors: u64,
    pub last_bus_error: u32,
    pub io_reads: u64,
    pub io_writes: u64,
    pub event_wakeups: u64,
}

#[repr(C)]
pub struct X68kBus {
    /// Cached base pointer and byte limits for the RAM fast path (placed at
    /// offsets 0/4/8 for short `l32i.n` loads on Xtensa).
    fast_ram_ptr: *mut u8,
    fast_ram_read_limit: u32,
    fast_ram_write_limit: u32,
    /// Remaining relative cycle limit for the active CPU slice (0 forces exit).
    pub slice_limit: u32,
    /// CPU cycle count at the start of the active slice.
    pub slice_base: u64,
    /// CPU cycle count at the start of the current instruction (updated lazily on I/O).
    pub now: u64,
    /// Cached `now - crtc.frame_start` (u32) at `slice_base` for fast `$E88001` H-SYNC reads.
    slice_frame_off: u32,
    pub ram_size: u32,
    /// $FF0000 is mirrored at $000000 until the RESET instruction.
    pub rom_overlay: bool,
    /// Current interrupt priority level presented to the CPU.
    pub ipl: u8,
    /// Set when vertical blanking starts.
    pub frame_ready: bool,
    pub nmi: bool,
    pub area_set: u8,
    pub mem: Memory,
    pub crtc: Crtc,
    pub vc: VideoCtrl,
    pub dmac: Dmac,
    pub mfp: Mfp,
    pub rtc: Rtc,
    pub sysport: SysPort,
    pub opm: Opm,
    pub adpcm: Adpcm,
    pub fdc: Fdc,
    pub scc: Scc,
    pub ppi: Ppi,
    pub ioc: Ioc,
    pub sprite: Sprite,
    pub keyboard: Keyboard,
    pub stats: BusStats,
    pub sprite_splits: Box<[SpriteSplit]>,
    pub sprite_split_count: u8,
}

impl X68kBus {
    pub fn new(ram_size: u32, iplrom: &[u8], cgrom: Option<&[u8]>, date: DateTime) -> Self {
        // Allocate large buffers first (PSRAM on ESP32-S3), then hot small
        // video tables (internal SRAM on ESP32-S3), and cold 16 KB SRAM last
        // so it overflows cleanly to PSRAM when internal SRAM is tight.
        let mut ipl = vec![0xFFu8; IPLROM_SIZE];
        let n = iplrom.len().min(IPLROM_SIZE);
        ipl[IPLROM_SIZE - n..].copy_from_slice(&iplrom[iplrom.len() - n..]);
        let mut cg = vec![0u8; CGROM_SIZE];
        if let Some(c) = cgrom {
            let n = c.len().min(CGROM_SIZE);
            cg[..n].copy_from_slice(&c[..n]);
        }
        let ram = vec![0; ram_size as usize];
        let gvram = vec![0; GVRAM_SIZE];
        let tvram = vec![0; TVRAM_SIZE];
        let written = Written::new();
        let sprite = Sprite::new();
        let vc = VideoCtrl::new();
        let tvram_row_nz = vec![0; 1024];
        let mut sram = vec![0u8; SRAM_SIZE];
        let sprite_splits = vec![SpriteSplit::empty(); MAX_SPRITE_SPLITS].into_boxed_slice();
        // Standard X68000 battery-backed SRAM defaults ($ED0000..$ED005F).
        sram[0x00..0x08].copy_from_slice(&[0x82, 0x77, 0x36, 0x38, 0x30, 0x30, 0x30, 0x57]); // "Ｘ68000W"
        sram[0x08..0x0C].copy_from_slice(&ram_size.to_be_bytes()); // installed main RAM size
        sram[0x0C..0x10].copy_from_slice(&0x00BF_FFFCu32.to_be_bytes()); // ROM boot addr
        sram[0x10..0x14].copy_from_slice(&0x00ED_0100u32.to_be_bytes()); // SRAM boot addr
        sram[0x14..0x18].copy_from_slice(&0xFFFF_FFFFu32.to_be_bytes()); // alarm off time
        sram[0x18..0x1A].copy_from_slice(&0x0000u16.to_be_bytes()); // boot device: STD
        sram[0x1A..0x1C].copy_from_slice(&0x4E07u16.to_be_bytes()); // RS-232C default
        sram[0x1C] = 0x00; // keyboard LED
        sram[0x1D] = 0x10; // CRT mode (768x512 31kHz)
        sram[0x22] = 0xFF; // alarm switch off
        sram[0x23] = 0x07; // key repeat start
        sram[0x24] = 0x02; // key repeat interval
        sram[0x25] = 0x00; // printer timeout / misc
        // Default text palettes 0..7 (black, cyan, yellow, white) and 8..15 ($4022).
        sram[0x2E..0x30].copy_from_slice(&0x0000u16.to_be_bytes());
        sram[0x30..0x32].copy_from_slice(&0xF83Eu16.to_be_bytes());
        sram[0x32..0x34].copy_from_slice(&0xFFC0u16.to_be_bytes());
        sram[0x34..0x36].copy_from_slice(&0xFFFEu16.to_be_bytes());
        sram[0x36..0x38].copy_from_slice(&0xDE6Cu16.to_be_bytes());
        sram[0x38..0x3A].copy_from_slice(&0x4022u16.to_be_bytes());
        sram[0x3A] = 0x06; // key repeat delay
        sram[0x3B] = 0x04; // key repeat rate
        let mut mem = Memory {
            ram,
            gvram,
            tvram,
            written,
            tvram_row_nz,
            sram,
            cgrom: cg,
            iplrom: ipl,
        };
        let fast_ram_ptr = mem.ram.as_mut_ptr();
        let aligned_ram = if (fast_ram_ptr as usize) & 1 == 0 { ram_size & !1 } else { 0 };
        X68kBus {
            fast_ram_ptr,
            // Starts 0 because `rom_overlay` mirrors IPL-ROM at $000000 until RESET.
            fast_ram_read_limit: 0,
            fast_ram_write_limit: aligned_ram,
            mem,
            ram_size,
            rom_overlay: true,
            area_set: 0,
            crtc: Crtc::new(),
            vc,
            dmac: Dmac::new(),
            mfp: Mfp::new(),
            rtc: Rtc::new(date),
            sysport: SysPort::new(),
            opm: Opm::new(),
            adpcm: Adpcm::new(),
            fdc: Fdc::new(),
            scc: Scc::new(),
            ppi: Ppi::new(),
            ioc: Ioc::new(),
            sprite,
            keyboard: Keyboard::new(),
            slice_limit: 0,
            slice_base: 0,
            now: 0,
            slice_frame_off: 0,
            ipl: 0,
            frame_ready: false,
            nmi: false,
            stats: BusStats::default(),
            sprite_splits,
            sprite_split_count: 0,
        }
    }

    /// Sprite registers and BG scroll/control that apply to line `y`.
    #[inline]
    pub fn sprite_state_for_line(&self, y: u32) -> (&[u16], &[u16; 9]) {
        let n = self.sprite_split_count as usize;
        for s in &self.sprite_splits[..n] {
            if y < s.y as u32 {
                return (&s.regs, &s.ctrl);
            }
        }
        (&self.sprite.regs[..512], &self.sprite.ctrl)
    }

    #[inline]
    fn sync_fast_ram(&mut self) {
        self.fast_ram_read_limit =
            if !self.rom_overlay && (self.fast_ram_ptr as usize) & 1 == 0 { self.ram_size & !1 } else { 0 };
    }

    /// Hardware reset of the devices (power on / reset switch).
    pub fn reset(&mut self) {
        self.rom_overlay = true;
        self.sync_fast_ram();
        self.mfp.reset();
        self.dmac.reset();
        self.fdc.reset();
        self.ioc = Ioc::new();
        self.sprite_split_count = 0;
        self.update_irq();
    }

    // ---------------------------------------------------------------
    // Interrupts and events
    // ---------------------------------------------------------------

    /// Recompute the interrupt level; stop the CPU if it changed.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn update_irq(&mut self) {
        self.ioc.fdc_int = self.fdc.int;
        if self.fdc.media_changed {
            self.fdc.media_changed = false;
            self.ioc.fdd_int = true;
        }
        let level = if self.nmi {
            7
        } else if self.mfp.irq() {
            6
        } else if self.dmac.irq() {
            3
        } else if self.ioc.irq() {
            1
        } else {
            0
        };
        self.mfp.irq_changed = false;
        self.dmac.irq_changed = false;
        self.fdc.irq_changed = false;
        self.opm.irq_changed = false;
        if level != self.ipl {
            self.ipl = level;
            self.slice_limit = 0;
        }
    }

    #[inline]
    fn irq_dirty(&self) -> bool {
        self.mfp.irq_changed || self.dmac.irq_changed || self.fdc.irq_changed || self.opm.irq_changed
    }

    /// Time of the next device event.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn next_event(&self) -> u64 {
        let mut t = self.crtc.next_event();
        let m = self.mfp.next_event_hc();
        if m != u64::MAX {
            t = t.min(m.div_ceil(2));
        }
        t = t.min(self.opm.next_event());
        t = t.min(self.fdc.next_event());
        t = t.min(self.keyboard.next_event(&self.mfp));
        let ch3 = self.dmac.ch[3];
        t = t.min(self.adpcm.next_event(
            ch3.active() && !ch3.dev_to_mem(),
            ch3.mtc,
            self.opm.ct1(),
            self.ppi.adpcm_rate(),
        ));
        t
    }

    /// Pull due ADPCM bytes from DMAC channel 3 up to `now` and update IRQs.
    #[inline(always)]
    pub fn sync_adpcm(&mut self, now: u64) {
        if self.adpcm.is_due(now) {
            self.sync_adpcm_slow(now);
        }
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn sync_adpcm_slow(&mut self, now: u64) {
        let ct1 = self.opm.ct1();
        let rate = self.ppi.adpcm_rate();
        let pan = self.ppi.adpcm_pan();
        let mut port = DmaCtx { dmac: &mut self.dmac, mem: &mut self.mem, ram_size: self.ram_size, ch: 3 };
        self.adpcm.advance(now, ct1, rate, pan, &mut port);
        if self.dmac.irq_changed {
            self.update_irq();
        }
    }

    /// Process every device event due at `now`.
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn process_events(&mut self, now: u64) {
        self.stats.event_wakeups += 1;
        self.now = now;
        let e = self.crtc.advance(now);
        if e.vdisp_changed {
            if e.vdisp {
                self.sprite_split_count = 0;
            }
            self.mfp.set_gpip(4, e.vdisp);
            self.mfp.tai_edge(e.vdisp);
        }
        if e.cirq_changed {
            if e.cirq_active && self.crtc.vdisp {
                let sy = self.crtc.visible_line() as u16;
                let idx = self.sprite_split_count as usize;
                if sy > 0 && idx < MAX_SPRITE_SPLITS && (idx == 0 || sy > self.sprite_splits[idx - 1].y) {
                    self.sprite_splits[idx].y = sy;
                    self.sprite_splits[idx].regs.copy_from_slice(&self.sprite.regs[..512]);
                    self.sprite_splits[idx].ctrl = self.sprite.ctrl;
                    self.sprite_split_count = (idx + 1) as u8;
                }
            }
            self.mfp.set_gpip(6, !e.cirq_active);
        }
        if e.frame_end {
            self.frame_ready = true;
        }
        self.mfp.advance(now * 2);
        self.opm.advance(now);
        self.mfp.set_gpip(3, !self.opm.irq());
        self.sync_adpcm(now);
        if self.fdc.next_event() <= now {
            let mut port = DmaCtx { dmac: &mut self.dmac, mem: &mut self.mem, ram_size: self.ram_size, ch: 0 };
            self.fdc.run_due(now, &mut port);
        }
        if let Some(b) = self.keyboard.due(now, &self.mfp) {
            self.mfp.receive(b);
        }
        self.update_irq();
    }

    // ---------------------------------------------------------------
    // Memory
    // ---------------------------------------------------------------

    #[inline(always)]
    fn gv_mode(&self) -> u16 {
        (self.crtc.regs[20] >> 8) & 7
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn gvram_read(&self, off: u32) -> u16 {
        let mode = self.gv_mode();
        let g = &self.mem.gvram;
        if mode & 4 != 0 {
            // 1024 x 1024, 16 colours: four 512 x 512 quadrants across
            // two planar byte planes (nibbles 0/1 in low plane, 2/3 in high).
            let y = (off >> 11) & 1023;
            let x = (off >> 1) & 1023;
            let p = (x >> 9) | ((y >> 9) << 1);
            let i = ((y & 511) * 512 + (x & 511)) as usize;
            let byte_off = (((p >> 1) as usize) << 18) + i;
            let sh = (p & 1) * 4;
            return ((g[byte_off] >> sh) & 0xF) as u16;
        }
        let page = off >> 19;
        let i = ((off & 0x7FFFF) >> 1) as usize;
        match mode & 3 {
            0 => {
                let byte_off = (((page >> 1) as usize) << 18) + i;
                let sh = (page & 1) * 4;
                ((g[byte_off] >> sh) & 0xF) as u16
            }
            1 => {
                if page < 2 {
                    g[((page as usize) << 18) + i] as u16
                } else {
                    0
                }
            }
            _ => {
                if page == 0 {
                    self.mem.gvram_word(i)
                } else {
                    0
                }
            }
        }
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn gvram_write(&mut self, off: u32, v: u16, mask: u16) {
        let mode = self.gv_mode();
        let g = &mut self.mem.gvram;
        if mode & 4 != 0 {
            if mask & 0x00FF == 0 {
                return;
            }
            let y = (off >> 11) & 1023;
            let x = (off >> 1) & 1023;
            let p = (x >> 9) | ((y >> 9) << 1);
            let i = ((y & 511) * 512 + (x & 511)) as usize;
            let byte_off = (((p >> 1) as usize) << 18) + i;
            let sh = (p & 1) * 4;
            let b = &mut g[byte_off];
            *b = (*b & !(0x0F << sh)) | (((v as u8) & 0x0F) << sh);
            self.mem.written.gvram(byte_off);
            return;
        }
        let page = off >> 19;
        let i = ((off & 0x7FFFF) >> 1) as usize;
        match mode & 3 {
            0 => {
                if mask & 0x00FF != 0 {
                    let byte_off = (((page >> 1) as usize) << 18) + i;
                    let sh = (page & 1) * 4;
                    let b = &mut g[byte_off];
                    *b = (*b & !(0x0F << sh)) | (((v as u8) & 0x0F) << sh);
                    self.mem.written.gvram(byte_off);
                }
            }
            1 => {
                if page < 2 && mask & 0x00FF != 0 {
                    let byte_off = ((page as usize) << 18) + i;
                    g[byte_off] = v as u8;
                    self.mem.written.gvram(byte_off);
                }
            }
            _ => {
                if page == 0 {
                    if mask & 0x00FF != 0 {
                        g[i] = v as u8;
                        self.mem.written.gvram(i);
                    }
                    if mask & 0xFF00 != 0 {
                        g[0x40000 + i] = (v >> 8) as u8;
                        self.mem.written.gvram(0x40000 + i);
                    }
                }
            }
        }
    }

    /// Two pixels at once, if they are on the same page.
    #[inline(always)]
    fn gvram_write_pair(&mut self, off: u32, hi: u16, lo: u16) -> bool {
        let mode = self.gv_mode();
        let g = &mut self.mem.gvram;
        if mode == 1 {
            // 256 colours, 2 pages: one byte per pixel, one page after the
            // other, so the index is just the word number.
            let i = (off >> 1) as usize;
            return match g.get_mut(i..i + 2) {
                Some(b) => {
                    b[0] = hi as u8;
                    b[1] = lo as u8;
                    self.mem.written.gvram(i);
                    self.mem.written.gvram(i + 1);
                    true
                }
                None => false,
            };
        }
        let page = (off >> 19) as usize;
        let i = ((off & 0x7FFFF) >> 1) as usize;
        if mode != 0 || i == 0x3FFFF {
            return false;
        }
        // 16 colours, 4 pages: two pages share a byte.
        let sh = (page & 1) * 4;
        let keep = !(0x0F << sh);
        let i = ((page >> 1) << 18) + i;
        if let Some(b) = g.get_mut(i..i + 2) {
            b[0] = (b[0] & keep) | ((hi as u8 & 0x0F) << sh);
            b[1] = (b[1] & keep) | ((lo as u8 & 0x0F) << sh);
            self.mem.written.gvram(i);
            self.mem.written.gvram(i + 1);
        }
        true
    }

    /// Bits of a text VRAM word that a write leaves alone (CRTC R21 bit 9,
    /// R23), and the planes written at once (R21 bit 8; 0 = only the plane
    /// of the address).
    #[inline(always)]
    fn tvram_access(&self) -> (u16, u32) {
        let r21 = self.crtc.regs[21] as u32;
        let keep = if r21 & 0x200 != 0 { self.crtc.regs[23] } else { 0 };
        let planes = if r21 & 0x100 != 0 { (r21 >> 4) & 0xF } else { 0 };
        (keep, if r21 & 0x100 != 0 && planes == 0 { 0x10 } else { planes })
    }

    /// Call `f` with the offset of each plane to write.
    #[inline(always)]
    fn tvram_planes(off: u32, planes: u32, mut f: impl FnMut(usize)) {
        if planes == 0 {
            return f(off as usize);
        }
        let local = (off & 0x1FFFF) as usize;
        for p in 0..4 {
            if planes & (1 << p) != 0 {
                f(p * 0x20000 + local);
            }
        }
    }

    fn tvram_write_byte(&mut self, off: u32, v: u8) {
        let (keep, planes) = self.tvram_access();
        let keep = if off & 1 == 0 { (keep >> 8) as u8 } else { keep as u8 };
        let mem = &mut self.mem;
        Self::tvram_planes(off, planes, |o| {
            let nv = (mem.tvram[o] & keep) | (v & !keep);
            mem.set_tvram_byte(o, nv);
        });
    }

    #[inline(always)]
    fn tvram_write_word(&mut self, off: u32, v: u16) {
        let (keep, planes) = self.tvram_access();
        let mem = &mut self.mem;
        Self::tvram_planes(off, planes, |o| mem.set_tvram_word(o, v, keep));
    }

    /// `false`: write it word by word (an odd word address or the end of a
    /// line).
    #[inline(always)]
    fn tvram_write_long(&mut self, off: u32, v: u32) -> bool {
        if off & 3 != 0 || self.mem.tvram.as_ptr() as usize & 3 != 0 {
            return false;
        }
        let (keep, planes) = self.tvram_access();
        let keep = (((keep as u32) << 16) | keep as u32).to_be();
        let v = v.to_be();
        let mem = &mut self.mem;
        Self::tvram_planes(off, planes, |o| mem.set_tvram_long(o, v, keep));
        true
    }

    #[cold]
    #[inline(never)]
    fn raster_copy(&mut self) {
        let r21 = self.crtc.regs[21];
        let r22 = self.crtc.regs[22];
        let src = ((r22 >> 8) as usize) * 512;
        let dst = ((r22 & 0xFF) as usize) * 512;
        for p in 0..4 {
            if r21 & (1 << p) != 0 {
                let base = p * 0x20000;
                self.mem.tvram.copy_within(base + src..base + src + 512, base + dst);
                self.mem.written.tvram(base + dst);
                self.mem.written.tvram(base + dst + 256);
            }
        }
        let dst_row = ((r22 & 0xFF) as usize) * 4;
        for i in 0..4 {
            self.mem.recompute_tvram_row(dst_row + i);
        }
    }

    #[cold]
    #[inline(never)]
    fn graphic_clear(&mut self) {
        let planes = self.crtc.regs[21] & 0xF;
        let mode = self.gv_mode();
        // Bits that are set to 0 in the two halves of the memory.
        let masks = match mode & 3 {
            3 => [0xFF; 2],
            1 => [planes & 3 != 0, planes & 0xC != 0].map(|on| if on { 0xFF } else { 0 }),
            _ => [planes, planes >> 2].map(|p| (p as u8 & 1) * 0x0F | (p as u8 >> 1 & 1) * 0xF0),
        };
        for (half, mask) in masks.into_iter().enumerate() {
            if mask == 0 {
                continue;
            }
            // Many programs clear a page before every picture, though there
            // is something in a part of it only: leave out what is 0 already.
            let blocks = self.mem.gvram[half * 0x40000..][..0x40000].chunks_exact_mut(256);
            for (bytes, state) in blocks.zip(&mut self.mem.written.0[half * 1024..]) {
                if Written::all_zero(*state) {
                    continue;
                }
                if mask == 0xFF {
                    bytes.fill(0);
                    *state = Written::CLEARED;
                } else {
                    bytes.iter_mut().for_each(|b| *b &= !mask);
                    *state = Written::YES;
                }
            }
        }
    }

    // ---------------------------------------------------------------
    // I/O
    // ---------------------------------------------------------------

    fn io_read_byte(&mut self, addr: u32) -> Result<u8, BusError> {
        self.stats.io_reads += 1;
        let now = self.now;
        let odd = addr & 1 != 0;
        Ok(match addr {
            0xE80000..=0xE81FFF => {
                let w = self.crtc.read_word((addr & 0x7FF) & !1);
                if odd {
                    w as u8
                } else {
                    (w >> 8) as u8
                }
            }
            0xE82000..=0xE83FFF => {
                let w = self.vc.read_word((addr & 0x1FFF) & !1);
                if odd {
                    w as u8
                } else {
                    (w >> 8) as u8
                }
            }
            0xE84000..=0xE85FFF => {
                let off = addr & 0xFF;
                if (0xC0..=0xFF).contains(&off) {
                    self.sync_adpcm(now);
                }
                self.dmac.read_byte(off)
            }
            0xE86000..=0xE87FFF => 0xFF,
            0xE88000..=0xE89FFF => {
                if !odd {
                    return Ok(0xFF);
                }
                let reg = (addr & 0x3F) >> 1;
                if reg == 0 {
                    let hs = self.crtc.hsync(now);
                    self.mfp.set_gpip(7, !hs);
                }
                let v = self.mfp.read(reg, now);
                if reg == 0x17 {
                    // Keyboard byte consumed: allow the next one.
                    self.keyboard.consumed(now);
                    self.slice_limit = 0;
                }
                if self.mfp.irq_changed {
                    self.update_irq();
                }
                v
            }
            0xE8A000..=0xE8BFFF => {
                if !odd {
                    return Ok(0xFF);
                }
                self.rtc.read((addr & 0x1F) >> 1, now)
            }
            0xE8C000..=0xE8DFFF => 0xFF,
            0xE8E000..=0xE8FFFF => {
                if !odd {
                    return Ok(0xFF);
                }
                self.sysport.read((addr & 0xF) >> 1)
            }
            0xE90000..=0xE91FFF => {
                if !odd {
                    return Ok(0xFF);
                }
                self.opm.read((addr & 3) >> 1)
            }
            0xE92000..=0xE93FFF => {
                if !odd {
                    return Ok(0xFF);
                }
                self.adpcm.read((addr & 3) >> 1)
            }
            0xE94000..=0xE95FFF => {
                if !odd {
                    return Ok(0xFF);
                }
                let v = self.fdc.read((addr & 7) >> 1);
                if self.fdc.irq_changed {
                    self.update_irq();
                }
                v
            }
            0xE96000..=0xE97FFF => {
                // SASI: no drive connected.
                if !odd {
                    0xFF
                } else {
                    0x00
                }
            }
            0xE98000..=0xE99FFF => {
                if !odd {
                    return Ok(0xFF);
                }
                self.scc.read((addr & 7) >> 1)
            }
            0xE9A000..=0xE9BFFF => {
                if !odd {
                    return Ok(0xFF);
                }
                self.ppi.read((addr & 7) >> 1)
            }
            0xE9C000..=0xE9DFFF => {
                if !odd {
                    return Ok(0xFF);
                }
                self.ioc.read((addr & 3) >> 1)
            }
            0xEB0000..=0xEBFFFF => {
                let w = self.sprite.read_word((addr & 0xFFFF) & !1);
                if odd {
                    w as u8
                } else {
                    (w >> 8) as u8
                }
            }
            // FPU board, expansion SCSI, user I/O: nothing there.
            0xE9E000..=0xE9FFFF | 0xEA0000..=0xEAFFFF | 0xEC0000..=0xECFFFF => return Err(self.bus_error(addr)),
            _ => 0xFF,
        })
    }

    fn io_write_byte(&mut self, addr: u32, v: u8) -> Result<(), BusError> {
        self.stats.io_writes += 1;
        let now = self.now;
        let odd = addr & 1 != 0;
        let (wv, mask) = if odd { (v as u16, 0x00FFu16) } else { ((v as u16) << 8, 0xFF00u16) };
        match addr {
            0xE80000..=0xE81FFF => {
                let a = self.crtc.write_word((addr & 0x7FF) & !1, wv, mask, now);
                self.crtc_action(a);
            }
            0xE82000..=0xE83FFF => self.vc.write_word((addr & 0x1FFF) & !1, wv, mask),
            0xE84000..=0xE85FFF => {
                let off = addr & 0xFF;
                if (0xC0..=0xFF).contains(&off) {
                    self.sync_adpcm(now);
                }
                let a = self.dmac.write_byte(off, v);
                self.dmac_action(a, off);
            }
            0xE86000..=0xE87FFF => {
                if odd {
                    self.area_set = v;
                }
            }
            0xE88000..=0xE89FFF => {
                if odd {
                    let reg = (addr & 0x3F) >> 1;
                    self.mfp.write(reg, v, now);
                    if self.mfp.irq_changed || reg == 0x15 {
                        self.slice_limit = 0;
                    }
                }
            }
            0xE8A000..=0xE8BFFF => {
                if odd {
                    self.rtc.write((addr & 0x1F) >> 1, v, now);
                }
            }
            0xE8C000..=0xE8DFFF => {}
            0xE8E000..=0xE8FFFF => {
                if odd {
                    self.sysport.write((addr & 0xF) >> 1, v);
                }
            }
            0xE90000..=0xE91FFF => {
                if odd {
                    let r = (addr & 3) >> 1;
                    let reg_addr = self.opm.addr_reg();
                    if r == 1 && reg_addr == 0x1B {
                        self.sync_adpcm(now);
                    }
                    self.opm.write(r, v, now);
                    if r == 1 && (reg_addr == 0x14 || reg_addr == 0x1B) {
                        self.slice_limit = 0;
                    }
                }
            }
            0xE92000..=0xE93FFF => {
                if odd {
                    self.sync_adpcm(now);
                    self.adpcm.write((addr & 3) >> 1, v, now);
                    self.slice_limit = 0;
                }
            }
            0xE94000..=0xE95FFF => {
                if odd {
                    self.fdc.write((addr & 7) >> 1, v, now);
                    self.slice_limit = 0;
                }
            }
            0xE96000..=0xE97FFF => {}
            0xE98000..=0xE99FFF => {
                if odd {
                    self.scc.write((addr & 7) >> 1, v);
                }
            }
            0xE9A000..=0xE9BFFF => {
                if odd {
                    let r = (addr & 7) >> 1;
                    if r >= 2 {
                        self.sync_adpcm(now);
                    }
                    self.ppi.write(r, v);
                    self.slice_limit = 0;
                }
            }
            0xE9C000..=0xE9DFFF => {
                if odd {
                    self.ioc.write((addr & 3) >> 1, v);
                    self.slice_limit = 0;
                }
            }
            0xEB0000..=0xEBFFFF => self.sprite.write_word((addr & 0xFFFF) & !1, wv, mask),
            0xE9E000..=0xE9FFFF | 0xEA0000..=0xEAFFFF | 0xEC0000..=0xECFFFF => return Err(self.bus_error(addr)),
            _ => {}
        }
        if self.irq_dirty() {
            self.update_irq();
        }
        Ok(())
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn crtc_action(&mut self, a: CrtcAction) {
        match a {
            CrtcAction::None => return,
            CrtcAction::TimingChanged => {
                self.mfp.set_gpip(6, !self.crtc.cirq_active);
                if self.mfp.irq_changed {
                    self.update_irq();
                }
            }
            CrtcAction::RasterCopy => self.raster_copy(),
            CrtcAction::GraphicClear => self.graphic_clear(),
        }
        // Timing registers or raster/clear operations may have moved the next event.
        self.slice_frame_off = self.crtc.frame_offset(self.now);
        self.slice_limit = 0;
    }

    fn dmac_action(&mut self, a: DmacAction, off: u32) {
        if let DmacAction::Start(ch) = a {
            let mut port = DmaCtx { dmac: &mut self.dmac, mem: &mut self.mem, ram_size: self.ram_size, ch };
            port.start();
            if port.dmac.ch[ch].reqg() < 2 {
                // Auto request: memory to memory, done at once.
                port.run_auto();
            } else if ch == 3 && self.adpcm.playing {
                self.adpcm.set_next_byte_at(self.now);
            }
        }
        if a != DmacAction::None || self.dmac.irq_changed || (off >= 0xC0 && self.dmac.ch[3].active()) {
            self.slice_limit = 0;
        }
    }

    #[cold]
    fn bus_error(&mut self, addr: u32) -> BusError {
        self.stats.bus_errors += 1;
        self.stats.last_bus_error = addr;
        BusError
    }

    /// Read a byte without side effects (debugger / text scraping).
    pub fn peek_byte(&self, addr: u32) -> u8 {
        let addr = addr & 0xFF_FFFF;
        match addr {
            a if a < self.ram_size => self.mem.ram[a as usize],
            0xE00000..=0xE7FFFF => self.mem.tvram[(addr - 0xE00000) as usize],
            0xED0000..=0xED3FFF => self.mem.sram[(addr - 0xED0000) as usize],
            0xF00000..=0xFBFFFF => self.mem.cgrom[(addr - 0xF00000) as usize],
            0xFE0000..=0xFFFFFF => self.mem.iplrom[(addr - 0xFE0000) as usize],
            _ => 0xFF,
        }
    }

    pub fn peek_word(&self, addr: u32) -> u16 {
        ((self.peek_byte(addr) as u16) << 8) | self.peek_byte(addr + 1) as u16
    }

    pub fn peek_long(&self, addr: u32) -> u32 {
        ((self.peek_word(addr) as u32) << 16) | self.peek_word(addr + 2) as u32
    }
}

impl X68kBus {
    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn read_byte_slow(&mut self, addr: u32, delta: u32) -> Result<u8, BusError> {
        if addr == 0xE88001 {
            self.stats.io_reads += 1;
            let hs = self.crtc.hsync_at_offset(self.slice_frame_off.wrapping_add(delta));
            let (v, raised) = self.mfp.update_hsync_and_read_gpip(!hs);
            if raised {
                self.update_irq();
            }
            return Ok(v);
        }
        if addr == 0xE90003 {
            self.stats.io_reads += 1;
            return Ok(self.opm.status_fast());
        }
        if addr < self.ram_size {
            if self.rom_overlay && addr < 0x10000 {
                return Ok(self.mem.iplrom[0x10000 + addr as usize]);
            }
            return Ok(self.mem.ram[addr as usize]);
        }
        match addr {
            0x000000..=0xBFFFFF => Err(self.bus_error(addr)),
            0xC00000..=0xDFFFFF => {
                let w = self.gvram_read((addr - 0xC00000) & !1);
                Ok(if addr & 1 != 0 { w as u8 } else { (w >> 8) as u8 })
            }
            0xE00000..=0xE7FFFF => Ok(self.mem.tvram[(addr - 0xE00000) as usize]),
            0xE80000..=0xECFFFF => {
                self.now = self.slice_base + delta as u64;
                self.io_read_byte(addr)
            }
            0xED0000..=0xED3FFF => Ok(self.mem.sram[(addr - 0xED0000) as usize]),
            0xED4000..=0xEFFFFF => Ok(0xFF),
            0xF00000..=0xFBFFFF => Ok(self.mem.cgrom[(addr - 0xF00000) as usize]),
            0xFC0000..=0xFDFFFF => Err(self.bus_error(addr)),
            _ => Ok(self.mem.iplrom[(addr - 0xFE0000) as usize]),
        }
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn read_word_slow(&mut self, addr: u32, delta: u32) -> Result<u16, BusError> {
        if addr < self.ram_size {
            let a = addr as usize;
            if self.rom_overlay && addr < 0x10000 {
                let r = &self.mem.iplrom;
                return Ok(((r[0x10000 + a] as u16) << 8) | r[0x10001 + a] as u16);
            }
            let r = &self.mem.ram;
            return Ok(((r[a] as u16) << 8) | r[a + 1] as u16);
        }
        if addr >= 0xFE0000 {
            let a = (addr - 0xFE0000) as usize;
            return Ok(((self.mem.iplrom[a] as u16) << 8) | self.mem.iplrom[a + 1] as u16);
        }
        match addr {
            0xC00000..=0xDFFFFF => Ok(self.gvram_read(addr - 0xC00000)),
            0xE00000..=0xE7FFFF => {
                let a = (addr - 0xE00000) as usize;
                Ok(((self.mem.tvram[a] as u16) << 8) | self.mem.tvram[a + 1] as u16)
            }
            0xE80000..=0xE83FFF => {
                Ok(if addr < 0xE82000 { self.crtc.read_word(addr & 0x7FF) } else { self.vc.read_word(addr & 0x1FFF) })
            }
            0xEB0000..=0xEBFFFF => Ok(self.sprite.read_word(addr & 0xFFFF)),
            0xF00000..=0xFBFFFF => {
                let a = (addr - 0xF00000) as usize;
                Ok(((self.mem.cgrom[a] as u16) << 8) | self.mem.cgrom[a + 1] as u16)
            }
            _ => {
                let hi = self.read_byte_slow(addr, delta)? as u16;
                let lo = self.read_byte_slow(addr + 1, delta)? as u16;
                Ok((hi << 8) | lo)
            }
        }
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn write_byte_slow(&mut self, addr: u32, val: u8, delta: u32) -> Result<(), BusError> {
        if addr < self.ram_size {
            self.mem.ram[addr as usize] = val;
            return Ok(());
        }
        match addr {
            0x000000..=0xBFFFFF => Err(self.bus_error(addr)),
            0xC00000..=0xDFFFFF => {
                let off = (addr - 0xC00000) & !1;
                if addr & 1 != 0 {
                    self.gvram_write(off, val as u16, 0x00FF);
                } else {
                    self.gvram_write(off, (val as u16) << 8, 0xFF00);
                }
                Ok(())
            }
            0xE00000..=0xE7FFFF => {
                self.tvram_write_byte(addr - 0xE00000, val);
                Ok(())
            }
            0xE90001 => {
                self.stats.io_writes += 1;
                self.opm.write(0, val, 0);
                Ok(())
            }
            0xE90003 => {
                self.stats.io_writes += 1;
                let now = self.slice_base + delta as u64;
                let reg_addr = self.opm.addr_reg();
                if reg_addr == 0x1B {
                    self.now = now;
                    self.sync_adpcm(now);
                    self.opm.write(1, val, now);
                    self.slice_limit = 0;
                } else {
                    self.opm.write(1, val, now);
                    if reg_addr == 0x14 {
                        self.update_irq();
                        self.slice_limit = 0;
                    }
                }
                Ok(())
            }
            0xE80000..=0xECFFFF => {
                self.now = self.slice_base + delta as u64;
                self.io_write_byte(addr, val)
            }
            0xED0000..=0xED3FFF => {
                if self.sysport.sram_write {
                    self.mem.sram[(addr - 0xED0000) as usize] = val;
                }
                Ok(())
            }
            0xFC0000..=0xFDFFFF => Err(self.bus_error(addr)),
            _ => Ok(()),
        }
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn write_word_slow(&mut self, addr: u32, val: u16, delta: u32) -> Result<(), BusError> {
        if addr < self.ram_size {
            let a = addr as usize;
            self.mem.ram[a] = (val >> 8) as u8;
            self.mem.ram[a + 1] = val as u8;
            return Ok(());
        }
        if addr >> 21 == 0xC00000 >> 21 && self.gv_mode() == 1 {
            // 256 colours: one byte per pixel, one page after the other.
            let i = ((addr & 0x1F_FFFF) >> 1) as usize;
            if let Some(b) = self.mem.gvram.get_mut(i) {
                *b = val as u8;
                self.mem.written.gvram(i);
            }
            return Ok(());
        }
        match addr {
            0xC00000..=0xDFFFFF => {
                self.gvram_write(addr - 0xC00000, val, 0xFFFF);
                Ok(())
            }
            0xE00000..=0xE7FFFF => {
                let off = addr - 0xE00000;
                self.tvram_write_word(off, val);
                Ok(())
            }
            0xE80000..=0xE83FFF => {
                if addr < 0xE82000 {
                    self.now = self.slice_base + delta as u64;
                    let a = self.crtc.write_word(addr & 0x7FF, val, 0xFFFF, self.now);
                    self.crtc_action(a);
                } else {
                    self.vc.write_word(addr & 0x1FFF, val, 0xFFFF);
                }
                Ok(())
            }
            0xEB0000..=0xEBFFFF => {
                self.sprite.write_word(addr & 0xFFFF, val, 0xFFFF);
                Ok(())
            }
            _ => {
                self.write_byte_slow(addr, (val >> 8) as u8, delta)?;
                self.write_byte_slow(addr + 1, val as u8, delta)
            }
        }
    }
}

impl m68k::Bus for X68kBus {
    #[inline(always)]
    fn read_byte(&mut self, addr: u32) -> Result<u8, BusError> {
        self.read_byte_at(addr, 0)
    }

    #[inline(always)]
    fn read_word(&mut self, addr: u32) -> Result<u16, BusError> {
        self.read_word_at(addr, 0)
    }

    #[inline(always)]
    fn write_byte(&mut self, addr: u32, val: u8) -> Result<(), BusError> {
        self.write_byte_at(addr, val, 0)
    }

    #[inline(always)]
    fn write_word(&mut self, addr: u32, val: u16) -> Result<(), BusError> {
        self.write_word_at(addr, val, 0)
    }

    #[inline(always)]
    fn read_byte_at(&mut self, addr: u32, delta: u32) -> Result<u8, BusError> {
        match self.try_read_byte_fast(addr) {
            Some(v) => Ok(v),
            None => self.read_byte_slow(addr, delta),
        }
    }

    #[inline(always)]
    fn read_word_at(&mut self, addr: u32, delta: u32) -> Result<u16, BusError> {
        match self.try_read_word_fast(addr) {
            Some(v) => Ok(v),
            None => self.read_word_slow(addr, delta),
        }
    }

    #[inline(always)]
    fn write_byte_at(&mut self, addr: u32, val: u8, delta: u32) -> Result<(), BusError> {
        if self.try_write_byte_fast(addr, val) {
            return Ok(());
        }
        self.write_byte_slow(addr, val, delta)
    }

    #[inline(always)]
    fn write_word_at(&mut self, addr: u32, val: u16, delta: u32) -> Result<(), BusError> {
        if self.try_write_word_fast(addr, val) {
            return Ok(());
        }
        self.write_word_slow(addr, val, delta)
    }

    // Main memory. Words are put together from bytes: on Xtensa this is
    // shorter than swapping a 16-bit value (and the same on a PC, where the
    // compiler finds the swap instruction).

    #[inline(always)]
    fn try_read_byte_fast(&self, addr: u32) -> Option<u8> {
        if addr < self.fast_ram_read_limit {
            return Some(unsafe { *self.fast_ram_ptr.add(addr as usize) });
        }
        None
    }

    #[inline(always)]
    fn try_read_word_fast(&self, addr: u32) -> Option<u16> {
        if addr < self.fast_ram_read_limit {
            debug_assert!(addr & 1 == 0);
            let p = unsafe { &*(self.fast_ram_ptr.add(addr as usize) as *const [u8; 2]) };
            return Some(((p[0] as u16) << 8) | p[1] as u16);
        }
        None
    }

    #[inline(always)]
    fn try_read_long_fast(&mut self, addr: u32) -> Option<u32> {
        if addr + 2 < self.fast_ram_read_limit {
            debug_assert!(addr & 1 == 0);
            let p = unsafe { self.fast_ram_ptr.add(addr as usize) };
            if cfg!(target_arch = "xtensa") {
                // Volatile, or the compiler turns this into a little endian
                // read and a (longer) swap.
                let b = |i: usize| unsafe { p.add(i).read_volatile() } as u32;
                return Some((((((b(0) << 8) | b(1)) << 8) | b(2)) << 8) | b(3));
            }
            return Some(u32::from_be_bytes(unsafe { *(p as *const [u8; 4]) }));
        }
        None
    }

    #[inline(always)]
    fn try_write_byte_fast(&mut self, addr: u32, val: u8) -> bool {
        if addr < self.fast_ram_write_limit {
            unsafe { *self.fast_ram_ptr.add(addr as usize) = val };
            return true;
        }
        false
    }

    #[inline(always)]
    fn try_write_word_fast(&mut self, addr: u32, val: u16) -> bool {
        if addr < self.fast_ram_write_limit {
            debug_assert!(addr & 1 == 0);
            unsafe { *(self.fast_ram_ptr.add(addr as usize) as *mut [u8; 2]) = val.to_be_bytes() };
            return true;
        }
        false
    }

    #[inline(always)]
    fn try_write_long_fast(&mut self, addr: u32, val: u32) -> bool {
        if addr + 2 < self.fast_ram_write_limit {
            debug_assert!(addr & 1 == 0);
            unsafe { *(self.fast_ram_ptr.add(addr as usize) as *mut [u8; 4]) = val.to_be_bytes() };
            return true;
        }
        false
    }

    /// Sprite registers, text VRAM and the common GVRAM modes.
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn try_write_long_io(&mut self, addr: u32, val: u32) -> bool {
        let (hi, lo) = ((val >> 16) as u16, val as u16);
        if addr >> 21 == 0xC00000 >> 21 {
            return self.gvram_write_pair(addr & 0x1F_FFFF, hi, lo);
        }
        if addr >> 19 == 0xE00000 >> 19 {
            return self.tvram_write_long(addr & 0x7_FFFF, val);
        }
        if addr >> 11 == 0xEB0000 >> 11 {
            return self.sprite.write_reg_pair(addr, hi, lo);
        }
        false
    }

    #[inline(always)]
    fn low_bytes(&mut self, addr: u32, words: u32) -> Option<&mut [u8]> {
        if addr >> 21 != 0xC00000 >> 21 || self.gv_mode() != 1 {
            return None;
        }
        let i = ((addr & 0x1F_FFFF) >> 1) as usize;
        let dots = self.mem.gvram.get_mut(i..i + words as usize)?;
        // At most 32 dots: one block of 256 or two.
        self.mem.written.gvram(i);
        self.mem.written.gvram(i + words as usize - 1);
        Some(dots)
    }

    fn reset_instruction(&mut self) {
        self.rom_overlay = false;
        self.sync_fast_ram();
        self.mfp.reset();
        self.dmac.reset();
        self.ioc = Ioc::new();
        self.sprite_split_count = 0;
        self.update_irq();
    }

    fn int_ack(&mut self, level: u8) -> IntAck {
        let v = match level {
            6 => self.mfp.ack(),
            3 => self.dmac.ack(),
            1 => self.ioc.ack(),
            7 => {
                self.nmi = false;
                None
            }
            _ => None,
        };
        self.update_irq();
        self.slice_limit = 0;
        match (level, v) {
            (_, Some(v)) => IntAck::Vector(v),
            (7, None) => IntAck::Autovector,
            _ => IntAck::Spurious,
        }
    }

    /// Everything here only changes in `process_events` (between slices) or
    /// by a write of the CPU, except the H-SYNC input of the MFP, which is
    /// computed from the time of the read.
    fn stable_until(&self, addr: u32, size: u32, bit: Option<u32>, delta: u32) -> (u32, bool) {
        if addr & 1 != 0 && size > 1 {
            return (0, false); // address error
        }
        if addr + size <= self.ram_size {
            return (if self.rom_overlay { 0 } else { u32::MAX }, false);
        }
        match addr {
            0xE88001 if size == 1 => {
                if self.mfp.hsync_irq_enabled() {
                    (0, false) // each edge may request an interrupt
                } else if matches!(bit, Some(b) if b != 7) {
                    // The H-SYNC level is latched by each read.
                    (u32::MAX, true)
                } else {
                    let left = self.crtc.hsync_stable_for(self.slice_frame_off.wrapping_add(delta));
                    (delta.saturating_add(left), true)
                }
            }
            0xE90003 | 0xE9A001 | 0xE9A003 if size == 1 => (u32::MAX, false),
            0xFE0000..=0xFFFFFF => (u32::MAX, false),
            _ => (0, false),
        }
    }

    #[inline(always)]
    fn start_slice(&mut self, base: u64, span: u32) {
        self.slice_base = base;
        self.slice_limit = span;
        self.slice_frame_off = self.crtc.frame_offset(base);
    }

    const LIMIT_WITHIN_SLICE: bool = true;
    #[inline(always)]
    fn slice_limit(&self) -> u32 {
        self.slice_limit
    }

    #[inline(always)]
    fn set_time(&mut self, now: u64) {
        self.now = now;
        self.slice_base = now;
        self.slice_frame_off = self.crtc.frame_offset(now);
    }

    #[inline(always)]
    fn deadline(&self) -> u64 {
        if self.slice_limit == 0 {
            0
        } else {
            u64::MAX
        }
    }
}

// -------------------------------------------------------------------
// DMA
// -------------------------------------------------------------------

/// One DMAC channel together with the memory it transfers to/from.
struct DmaCtx<'a> {
    dmac: &'a mut Dmac,
    mem: &'a mut Memory,
    ram_size: u32,
    ch: usize,
}

impl DmaCtx<'_> {
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn mem_read8(&self, addr: u32) -> Option<u8> {
        let addr = addr & 0xFF_FFFF;
        match addr {
            a if a < self.ram_size => Some(self.mem.ram[a as usize]),
            0xE00000..=0xE7FFFF => Some(self.mem.tvram[(addr - 0xE00000) as usize]),
            0xED0000..=0xED3FFF => Some(self.mem.sram[(addr - 0xED0000) as usize]),
            0xF00000..=0xFBFFFF => Some(self.mem.cgrom[(addr - 0xF00000) as usize]),
            0xFE0000..=0xFFFFFF => Some(self.mem.iplrom[(addr - 0xFE0000) as usize]),
            0xC00000..=0xDFFFFF => {
                // 65536-colour view (other modes are rarely DMA'd).
                let i = (((addr - 0xC00000) & 0x7FFFF) >> 1) as usize;
                let off = if addr & 1 != 0 { i } else { 0x40000 + i };
                Some(self.mem.gvram[off])
            }
            _ => None,
        }
    }

    fn mem_write8(&mut self, addr: u32, v: u8) -> bool {
        let addr = addr & 0xFF_FFFF;
        match addr {
            a if a < self.ram_size => self.mem.ram[a as usize] = v,
            0xE00000..=0xE7FFFF => self.mem.set_tvram_byte((addr - 0xE00000) as usize, v),
            0xC00000..=0xDFFFFF => {
                let i = (((addr - 0xC00000) & 0x7FFFF) >> 1) as usize;
                let off = if addr & 1 != 0 { i } else { 0x40000 + i };
                self.mem.gvram[off] = v;
                self.mem.written.gvram(off);
            }
            _ => return false,
        }
        true
    }

    fn read_table_long(&self, addr: u32) -> u32 {
        let mut v = 0u32;
        for i in 0..4 {
            v = (v << 8) | self.mem_read8(addr + i).unwrap_or(0) as u32;
        }
        v
    }

    /// Load the next chain entry. Returns false at the end of the chain.
    fn load_chain(&mut self) -> bool {
        let c = self.dmac.ch[self.ch];
        match c.chain() {
            2 => {
                if c.btc == 0 {
                    return false;
                }
                let mar = self.read_table_long(c.bar);
                let mtc = (self.read_table_long(c.bar + 4) >> 16) as u16;
                let ch = &mut self.dmac.ch[self.ch];
                ch.mar = mar;
                ch.mtc = mtc;
                ch.bar = c.bar + 6;
                ch.btc = c.btc - 1;
                true
            }
            3 => {
                if c.bar == 0 {
                    return false;
                }
                let mar = self.read_table_long(c.bar);
                let mtc = (self.read_table_long(c.bar + 4) >> 16) as u16;
                let link = self.read_table_long(c.bar + 6);
                let ch = &mut self.dmac.ch[self.ch];
                ch.mar = mar;
                ch.mtc = mtc;
                ch.bar = link;
                true
            }
            _ => false,
        }
    }

    fn start(&mut self) {
        if self.dmac.ch[self.ch].chain() >= 2 {
            self.load_chain();
        }
    }

    /// After one operand: count down, follow chains, complete.
    fn after_operand(&mut self) -> Dma {
        let ch = &mut self.dmac.ch[self.ch];
        let step = ch.mem_step() * ch.size() as i32;
        ch.mar = ch.mar.wrapping_add(step as u32);
        ch.mtc = ch.mtc.wrapping_sub(1);
        if ch.mtc == 0 {
            if self.load_chain() {
                return Dma::Ok;
            }
            self.dmac.complete(self.ch, true, 0);
            return Dma::Tc;
        }
        Dma::Ok
    }

    /// Memory to memory with auto request: run the whole transfer.
    fn run_auto(&mut self) {
        let mut guard = 0u32;
        while self.dmac.ch[self.ch].active() && guard < 0x100_0000 {
            guard += 1;
            let c = self.dmac.ch[self.ch];
            let size = c.size();
            let (src, dst) = if c.dev_to_mem() { (c.dar, c.mar) } else { (c.mar, c.dar) };
            for i in 0..size {
                let b = match self.mem_read8(src + i) {
                    Some(b) => b,
                    None => {
                        self.dmac.complete(self.ch, false, 0x09);
                        return;
                    }
                };
                if !self.mem_write8(dst + i, b) {
                    self.dmac.complete(self.ch, false, 0x0A);
                    return;
                }
            }
            let ch = &mut self.dmac.ch[self.ch];
            let dstep = ch.dev_step() * size as i32;
            ch.dar = ch.dar.wrapping_add(dstep as u32);
            if self.after_operand() == Dma::Tc {
                return;
            }
        }
    }
}

impl DmaPort for DmaCtx<'_> {
    fn put(&mut self, b: u8) -> Dma {
        let c = self.dmac.ch[self.ch];
        if c.csr & CSR_ACT == 0 || !c.dev_to_mem() {
            return Dma::Stop;
        }
        if !self.mem_write8(c.mar, b) {
            self.dmac.complete(self.ch, false, 0x09);
            return Dma::Stop;
        }
        self.after_operand()
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn get(&mut self) -> (u8, Dma) {
        let c = self.dmac.ch[self.ch];
        if c.csr & CSR_ACT == 0 || c.dev_to_mem() {
            return (0, Dma::Stop);
        }
        let b = match self.mem_read8(c.mar) {
            Some(b) => b,
            None => {
                self.dmac.complete(self.ch, false, 0x09);
                return (0, Dma::Stop);
            }
        };
        (b, self.after_operand())
    }
}

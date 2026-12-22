//! CRTC (VICON): display timing, scroll registers, text raster copy.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Timing is event driven. The CRTC knows the line period and the frame
//! length from R00/R04/R20, and reports the next line at which something
//! observable changes (V-DISP start/end, raster interrupt line, frame end).
//! H-SYNC is computed on demand from the current time.

/// Dot clock oscillators.
const OSC_HIGH: u64 = 69_552_000; // 31 kHz modes
const OSC_LOW: u64 = 38_864_000; // 15 kHz modes
const CPU_HZ: u64 = 10_000_000;

#[derive(Clone, Copy, Default)]
pub struct CrtcEdges {
    /// V-DISP changed (new level in `vdisp`).
    pub vdisp_changed: bool,
    pub vdisp: bool,
    /// Raster interrupt line changed (new level in `cirq_active`).
    pub cirq_changed: bool,
    pub cirq_active: bool,
    /// Vertical blanking started: a frame has been displayed.
    pub frame_end: bool,
}

#[derive(Clone)]
pub struct Crtc {
    pub regs: [u16; 24],
    /// Operation port ($E80481).
    pub op: u8,
    /// CPU cycle at which the current frame (line 0) started.
    frame_start: u64,
    /// Line period in 1/65536 CPU cycles.
    line_fp: u64,
    /// Precomputed whole-cycle line period, reciprocal (`2^32 / line_cycles`),
    /// and H-SYNC pulse width in cycles for division-free `hsync()`.
    line_cycles: u32,
    line_recip: u32,
    hsync_cycles: u32,
    total_lines: u32,
    /// Last line boundary processed.
    cur_line: u32,
    pub vdisp: bool,
    pub cirq_active: bool,
    pub frame_count: u64,
}

impl Crtc {
    pub fn new() -> Self {
        let mut c = Crtc {
            regs: [0; 24],
            op: 0,
            frame_start: 0,
            line_fp: 0,
            line_cycles: 1,
            line_recip: 0,
            hsync_cycles: 0,
            total_lines: 1,
            cur_line: 0,
            vdisp: false,
            cirq_active: false,
            frame_count: 0,
        };
        // 768x512 31 kHz until the IPL programs the CRTC.
        let init: [(usize, u16); 10] = [
            (0, 0x89),
            (1, 0x0E),
            (2, 0x1C),
            (3, 0x7C),
            (4, 0x237),
            (5, 0x05),
            (6, 0x28),
            (7, 0x228),
            (8, 0x1B),
            (20, 0x0016),
        ];
        for (i, v) in init {
            c.regs[i] = v;
        }
        c.recompute(0);
        c
    }

    fn compute_line_fp(&self) -> u64 {
        let r20 = self.regs[20];
        let htotal = ((self.regs[0] & 0xFF) as u64 + 1).max(16) * 8;
        let high = r20 & 0x10 != 0;
        let hd = r20 & 3;
        let (osc, div) = if high {
            (
                OSC_HIGH,
                match hd {
                    0 => 6,
                    1 => 3,
                    _ => 2,
                },
            )
        } else {
            (
                OSC_LOW,
                match hd {
                    0 => 8,
                    1 => 4,
                    _ => 2,
                },
            )
        };
        ((htotal * div * CPU_HZ) << 16) / osc
    }

    /// Recompute timing after a register change, keeping the current line.
    fn recompute(&mut self, now: u64) {
        let line = self.line_at(now);
        self.line_fp = self.compute_line_fp();
        let lc = ((self.line_fp >> 16) as u32).max(1);
        self.line_cycles = lc;
        self.line_recip = ((1u64 << 32) / lc as u64) as u32;
        let htotal = (self.regs[0] & 0xFF) as u64 + 1;
        let sync_end = (self.regs[1] & 0xFF) as u64 + 1;
        self.hsync_cycles = ((sync_end * self.line_fp) / (htotal << 16)) as u32;
        self.total_lines = ((self.regs[4] & 0x3FF) as u32 + 1).max(2);
        let line = line.min(self.total_lines - 1);
        self.frame_start = now.saturating_sub((line as u64 * self.line_fp) >> 16);
        self.cur_line = line;
    }

    /// Current line (0 = start of the frame).
    pub fn line_at(&self, now: u64) -> u32 {
        if self.line_fp == 0 {
            return 0;
        }
        let dt = now.saturating_sub(self.frame_start);
        let l = ((dt << 16) / self.line_fp) as u32;
        l.min(self.total_lines.saturating_sub(1))
    }

    fn line_time(&self, line: u32) -> u64 {
        self.frame_start + ((line as u64 * self.line_fp) >> 16)
    }

    pub fn frame_cycles(&self) -> u64 {
        (self.total_lines as u64 * self.line_fp) >> 16
    }

    pub fn vdisp_start(&self) -> u32 {
        (self.regs[6] & 0x3FF) as u32
    }
    fn vdisp_end(&self) -> u32 {
        (self.regs[7] & 0x3FF) as u32
    }
    fn raster_line(&self) -> u32 {
        (self.regs[9] & 0x3FF) as u32
    }

    #[inline(always)]
    pub fn is_line_doubled(&self) -> bool {
        let r20 = self.regs[20];
        (r20 & 0x10 != 0) && ((r20 >> 2) & 3 == 0)
    }

    /// Current visible scanline index (0-based within active display).
    #[inline(always)]
    pub fn visible_line(&self) -> u32 {
        let dy = self.cur_line.saturating_sub(self.vdisp_start());
        if self.is_line_doubled() { dy / 2 } else { dy }
    }

    fn vdisp_for(&self, line: u32) -> bool {
        line >= self.vdisp_start() && line < self.vdisp_end()
    }

    /// Next line boundary after `line` where state may change.
    fn next_boundary(&self, line: u32) -> u32 {
        let mut next = self.total_lines;
        for c in [self.vdisp_start(), self.vdisp_end(), self.raster_line(), self.raster_line() + 1] {
            if c > line && c < next {
                next = c;
            }
        }
        next
    }

    /// Time of the next event (CPU cycles).
    pub fn next_event(&self) -> u64 {
        self.line_time(self.next_boundary(self.cur_line))
    }

    /// Process all line boundaries up to `now`.
    pub fn advance(&mut self, now: u64) -> CrtcEdges {
        let mut e = CrtcEdges::default();
        loop {
            let nb = self.next_boundary(self.cur_line);
            let t = self.line_time(nb);
            if t > now {
                break;
            }
            if nb >= self.total_lines {
                self.frame_start = t;
                self.cur_line = 0;
                self.frame_count += 1;
            } else {
                self.cur_line = nb;
            }
            let v = self.vdisp_for(self.cur_line);
            if v != self.vdisp {
                self.vdisp = v;
                e.vdisp_changed = true;
                e.vdisp = v;
                if !v {
                    e.frame_end = true;
                }
            }
            let c = self.cur_line == self.raster_line();
            if c != self.cirq_active {
                self.cirq_active = c;
                e.cirq_changed = true;
                e.cirq_active = c;
            }
        }
        e
    }

    /// Cycles elapsed since the start of the current frame (safe for 32-bit H-SYNC math).
    #[inline(always)]
    pub fn frame_offset(&self, now: u64) -> u32 {
        now.saturating_sub(self.frame_start) as u32
    }

    /// H-SYNC level at `dt` cycles after `frame_start` (division-free).
    #[inline(always)]
    pub fn hsync_at_offset(&self, dt: u32) -> bool {
        let q = ((dt as u64 * self.line_recip as u64) >> 32) as u32;
        let mut rem = dt.wrapping_sub(q.wrapping_mul(self.line_cycles));
        if rem >= self.line_cycles {
            rem -= self.line_cycles;
        }
        rem < self.hsync_cycles
    }

    /// Cycles from `dt` (after `frame_start`) to the next change of
    /// `hsync_at_offset`; at least 1.
    pub fn hsync_stable_for(&self, dt: u32) -> u32 {
        let rem = dt % self.line_cycles.max(1);
        let end = if rem < self.hsync_cycles { self.hsync_cycles } else { self.line_cycles };
        end.saturating_sub(rem).max(1)
    }

    /// H-SYNC level at `now` (true during the horizontal sync pulse).
    #[inline(always)]
    pub fn hsync(&self, now: u64) -> bool {
        if self.line_fp == 0 {
            return false;
        }
        self.hsync_at_offset(self.frame_offset(now))
    }

    // ---------------------------------------------------------------
    // Display geometry used by the renderer
    // ---------------------------------------------------------------

    /// Visible width in dots.
    pub fn display_width(&self) -> u32 {
        let hd = self.regs[20] & 3;
        let chars = (self.regs[3] & 0xFF).saturating_sub(self.regs[2] & 0xFF) as u32;
        let w = chars * 8;
        let w = if w == 0 { 768 } else { w };
        match hd {
            0 => w.min(256),
            1 => w.min(512),
            _ => w.min(768),
        }
    }

    /// Visible height in lines (as shown; 256-line modes on 31 kHz are
    /// line doubled, so they report 256).
    pub fn display_height(&self) -> u32 {
        let lines = self.vdisp_end().saturating_sub(self.vdisp_start());
        let lines = if lines == 0 { 512 } else { lines };
        let r20 = self.regs[20];
        let high = r20 & 0x10 != 0;
        let vd = (r20 >> 2) & 3;
        if high && vd == 0 {
            (lines / 2).max(1)
        } else {
            lines.min(1024)
        }
    }

    // ---------------------------------------------------------------
    // Registers
    // ---------------------------------------------------------------

    pub fn read_word(&self, offset: u32) -> u16 {
        match offset {
            0x000..=0x02F => {
                let r = (offset / 2) as usize;
                // Only some registers read back; the rest read as 0.
                match r {
                    9..=19 | 20 | 21 | 22 | 23 => self.regs[r],
                    _ => 0,
                }
            }
            0x480 => self.op as u16,
            _ => 0,
        }
    }

    /// Write a register word. Returns `RasterCopy` / `GraphicClear` when the
    /// bus must perform a memory operation, `TimingChanged` when display or
    /// interrupt timing moved, or `None` for scroll/non-timing writes.
    pub fn write_word(&mut self, offset: u32, v: u16, mask: u16, now: u64) -> CrtcAction {
        match offset {
            0x000..=0x02F => {
                let r = (offset / 2) as usize;
                let nv = (self.regs[r] & !mask) | (v & mask);
                let old = self.regs[r];
                self.regs[r] = nv;
                let mut timing_changed = false;
                if matches!(r, 0 | 1 | 4 | 20) && old != nv {
                    self.recompute(now);
                    timing_changed = true;
                }
                if matches!(r, 6 | 7 | 9) && old != nv {
                    // Re-evaluate the boundary and raster-match state after the change
                    // so chained R09 raster interrupts fire again in the same frame.
                    self.cur_line = self.line_at(now);
                    self.cirq_active = self.cur_line == self.raster_line();
                    timing_changed = true;
                }
                if r == 22 && self.op & 0x08 != 0 {
                    return CrtcAction::RasterCopy;
                }
                if timing_changed {
                    CrtcAction::TimingChanged
                } else {
                    CrtcAction::None
                }
            }
            0x480 => {
                let nv = ((self.op as u16 & !mask) | (v & mask)) as u8;
                self.op = nv;
                if nv & 0x02 != 0 {
                    self.op &= !0x02;
                    return CrtcAction::GraphicClear;
                }
                if nv & 0x08 != 0 {
                    return CrtcAction::RasterCopy;
                }
                CrtcAction::None
            }
            _ => CrtcAction::None,
        }
    }
}

impl Default for Crtc {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrtcAction {
    None,
    TimingChanged,
    RasterCopy,
    GraphicClear,
}

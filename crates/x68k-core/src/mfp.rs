//! MC68901 MFP (multi-function peripheral).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Timers are evaluated lazily: a running timer stores the time it was
//! (re)started and the counter value at that time, so the counter can be
//! computed for any instant and the next timeout is known in advance. The
//! machine only has to wake the CPU loop at timeouts (event driven), never
//! per instruction.
//!
//! Time is measured in CPU half-cycles (10 MHz CPU, 4 MHz MFP clock: one
//! MFP clock = 2.5 CPU cycles = 5 half-cycles).
//!
//! X68000 wiring (MFP vector base is set by the IOCS through VR):
//! - GPIP0 RTC alarm, GPIP1 EXPON, GPIP2 POWER switch, GPIP3 OPM IRQ,
//!   GPIP4 V-DISP, GPIP5 (unused), GPIP6 CRTC raster IRQ, GPIP7 H-SYNC.
//! - TAI is V-DISP (timer A event mode counts frames).
//! - The USART talks to the keyboard.

pub const CH_GPIP0: u8 = 0;
pub const CH_GPIP3: u8 = 3;
pub const CH_GPIP4: u8 = 6;
pub const CH_TIMER_D: u8 = 4;
pub const CH_TIMER_C: u8 = 5;
pub const CH_GPIP6: u8 = 14;
pub const CH_GPIP7: u8 = 15;

const CH_TIMER_A: u8 = 13;
const CH_RX_FULL: u8 = 12;
const CH_TX_EMPTY: u8 = 10;
const CH_TIMER_B: u8 = 8;

const PRESCALE: [u64; 8] = [0, 4, 10, 16, 50, 64, 100, 200];
/// Half-cycles per MFP clock.
const HC_PER_MFP: u64 = 5;

#[derive(Clone, Copy, Default)]
struct Timer {
    /// Control register (low 4 bits mode).
    ctrl: u8,
    /// Data register (reload value; 0 means 256).
    reload: u8,
    /// Counter value when stopped / at `start`.
    counter: u32,
    /// Time (half-cycles) of the last re-anchor while running in delay mode.
    start: u64,
}

impl Timer {
    fn delay_mode(&self) -> bool {
        let m = self.ctrl & 0x0F;
        m != 0 && m & 0x08 == 0
    }
    fn event_mode(&self) -> bool {
        self.ctrl & 0x0F == 0x08
    }
    fn period(&self) -> u64 {
        PRESCALE[(self.ctrl & 7) as usize] * HC_PER_MFP
    }
    fn reload_val(&self) -> u32 {
        if self.reload == 0 {
            256
        } else {
            self.reload as u32
        }
    }
    /// Counter value at time `t` (delay mode).
    fn value_at(&self, t: u64) -> u32 {
        if !self.delay_mode() {
            return self.counter;
        }
        let n = t.saturating_sub(self.start) / self.period();
        let c0 = self.counter as u64;
        if n < c0 {
            (c0 - n) as u32
        } else {
            let r = self.reload_val() as u64;
            let k = (n - c0) % r;
            (r - k) as u32
        }
    }
    /// Time of the next timeout strictly after the anchor (delay mode).
    fn next_timeout(&self) -> u64 {
        self.start + self.period() * self.counter as u64
    }
}

#[derive(Clone)]
pub struct Mfp {
    /// External levels on the GPIP pins.
    gpip_in: u8,
    gpdr: u8,
    aer: u8,
    ddr: u8,
    /// Edge-detector state: last value of (input XOR AER) per pin.
    edge_state: u8,
    ier: u16,
    ipr: u16,
    isr: u16,
    imr: u16,
    vr: u8,
    timers: [Timer; 4],
    scr: u8,
    ucr: u8,
    rsr: u8,
    tsr: u8,
    rx_data: u8,
    /// Bytes written to UDR (to the keyboard) not yet consumed by the host.
    pub tx_log: [u8; 16],
    pub tx_count: usize,
    /// Interrupt state changed since last checked by the bus.
    pub irq_changed: bool,
}

impl Mfp {
    pub fn new() -> Self {
        let mut m = Mfp {
            gpip_in: 0,
            gpdr: 0,
            aer: 0,
            ddr: 0,
            edge_state: 0,
            ier: 0,
            ipr: 0,
            isr: 0,
            imr: 0,
            vr: 0,
            timers: [Timer::default(); 4],
            scr: 0,
            ucr: 0,
            rsr: 0,
            tsr: 0x80,
            rx_data: 0,
            tx_log: [0; 16],
            tx_count: 0,
            irq_changed: true,
        };
        // Idle levels: RTC alarm high, EXPON/POWER low, OPM IRQ inactive
        // (high), GPIP5 high, raster IRQ inactive (high).
        m.gpip_in = 0b1110_1001;
        m.edge_state = m.gpip_in ^ m.aer;
        m
    }

    pub fn reset(&mut self) {
        let gp = self.gpip_in;
        *self = Mfp::new();
        self.gpip_in = gp;
        self.edge_state = gp ^ self.aer;
    }

    // ---------------------------------------------------------------
    // Interrupts
    // ---------------------------------------------------------------

    fn request(&mut self, ch: u8) {
        let bit = 1u16 << ch;
        if self.ier & bit != 0 {
            self.ipr |= bit;
            self.irq_changed = true;
        }
    }

    /// Interrupt output (level 6 on the X68000).
    pub fn irq(&self) -> bool {
        let pend = self.ipr & self.imr;
        if pend == 0 {
            return false;
        }
        if self.vr & 0x08 != 0 && self.isr != 0 {
            // Software end-of-interrupt: only higher priorities than the
            // highest one in service get through.
            let hp = 15 - pend.leading_zeros();
            let hs = 15 - self.isr.leading_zeros();
            return hp > hs;
        }
        true
    }

    /// Interrupt acknowledge: returns the vector number.
    pub fn ack(&mut self) -> Option<u8> {
        let pend = self.ipr & self.imr;
        if pend == 0 {
            return None;
        }
        let ch = 15 - pend.leading_zeros() as u16;
        let bit = 1u16 << ch;
        self.ipr &= !bit;
        if self.vr & 0x08 != 0 {
            self.isr |= bit;
        }
        self.irq_changed = true;
        Some((self.vr & 0xF0) | ch as u8)
    }

    // ---------------------------------------------------------------
    // GPIP inputs from the rest of the machine
    // ---------------------------------------------------------------

    /// Set the level of GPIP pin `pin`. Generates an interrupt on the
    /// active edge selected by AER.
    pub fn set_gpip(&mut self, pin: u8, level: bool) {
        let bit = 1u8 << pin;
        let old = self.gpip_in;
        if level {
            self.gpip_in |= bit;
        } else {
            self.gpip_in &= !bit;
        }
        if old != self.gpip_in {
            self.check_edges();
        }
    }

    pub fn gpip_level(&self, pin: u8) -> bool {
        self.gpip_in & (1 << pin) != 0
    }

    /// Fast path for reading MFP GPIP ($E88001) after updating pin 7 (H-SYNC).
    /// Returns `(gpip_value, irq_raised)`. Exact match to `set_gpip(7, level)` + `read(0, now)`.
    #[inline(always)]
    pub fn update_hsync_and_read_gpip(&mut self, level: bool) -> (u8, bool) {
        let old = self.gpip_in;
        let new_gpip = if level { old | 0x80 } else { old & 0x7F };
        let mut raised = false;
        if new_gpip != old {
            self.gpip_in = new_gpip;
            let new_s7 = (new_gpip ^ self.aer) & 0x80;
            let fell7 = (self.edge_state & 0x80) & !new_s7;
            self.edge_state = (self.edge_state & 0x7F) | new_s7;
            if fell7 != 0 && (self.ddr & 0x80) == 0 && (self.ier & (1 << CH_GPIP7)) != 0 {
                self.ipr |= 1 << CH_GPIP7;
                self.irq_changed = true;
                raised = true;
            }
        }
        let val = (new_gpip & !self.ddr) | (self.gpdr & self.ddr);
        (val, raised)
    }

    /// Can an edge of the H-SYNC input (GPIP7) request an interrupt?
    pub fn hsync_irq_enabled(&self) -> bool {
        self.ddr & 0x80 == 0 && self.ier & (1 << CH_GPIP7) != 0
    }

    /// The 68901 XORs each input with its AER bit and interrupts on a
    /// 1 -> 0 transition of the result.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn check_edges(&mut self) {
        let s = self.gpip_in ^ self.aer;
        let fell = self.edge_state & !s;
        self.edge_state = s;
        for pin in 0..8u8 {
            if fell & (1 << pin) != 0 && self.ddr & (1 << pin) == 0 {
                let ch = match pin {
                    0..=3 => pin,
                    4 | 5 => pin + 2,
                    _ => pin + 8,
                };
                self.request(ch);
            }
        }
    }

    /// Edge on the timer A input (V-DISP on the X68000). `level` is the new
    /// level; the active edge follows AER bit 4.
    pub fn tai_edge(&mut self, level: bool) {
        let active_high = self.aer & 0x10 != 0;
        if level != active_high {
            return;
        }
        let t = &mut self.timers[0];
        if t.event_mode() {
            if t.counter <= 1 {
                t.counter = t.reload_val();
                self.request(CH_TIMER_A);
            } else {
                t.counter -= 1;
            }
        }
    }

    // ---------------------------------------------------------------
    // Timers
    // ---------------------------------------------------------------

    /// Earliest timer timeout (half-cycles) that will raise an interrupt.
    pub fn next_event_hc(&self) -> u64 {
        let mut next = u64::MAX;
        let chans = [CH_TIMER_A, CH_TIMER_B, CH_TIMER_C, CH_TIMER_D];
        for (i, t) in self.timers.iter().enumerate() {
            if t.delay_mode() && self.ier & (1 << chans[i]) != 0 {
                next = next.min(t.next_timeout());
            }
        }
        next
    }

    /// Process timer timeouts up to `now_hc`.
    pub fn advance(&mut self, now_hc: u64) {
        let chans = [CH_TIMER_A, CH_TIMER_B, CH_TIMER_C, CH_TIMER_D];
        for i in 0..4 {
            let t = self.timers[i];
            if !t.delay_mode() {
                continue;
            }
            let mut t = t;
            let mut fired = false;
            let first = t.next_timeout();
            if first <= now_hc {
                // O(1) catch-up: count the whole reload periods that passed.
                let span = t.period() * t.reload_val() as u64;
                let extra = (now_hc - first) / span;
                t.start = first + extra * span;
                t.counter = t.reload_val();
                fired = true;
            }
            self.timers[i] = t;
            if fired {
                self.request(chans[i]);
            }
        }
    }

    /// Bring timers that do not interrupt (and so have no events) up to
    /// date, so that their anchors do not drift far into the past.
    fn settle(&mut self, now_hc: u64) {
        for t in self.timers.iter_mut() {
            if t.delay_mode() {
                let v = t.value_at(now_hc);
                let p = t.period();
                let n = (now_hc - t.start.min(now_hc)) / p;
                // Re-anchor at the last tick boundary.
                t.start += n * p;
                t.counter = v;
            }
        }
    }

    fn write_timer_ctrl(&mut self, i: usize, v: u8, now_hc: u64) {
        let t = &mut self.timers[i];
        let was_delay = t.delay_mode();
        if was_delay {
            t.counter = t.value_at(now_hc);
        }
        t.ctrl = v & 0x1F;
        if t.delay_mode() {
            t.start = now_hc;
            if t.counter == 0 {
                t.counter = t.reload_val();
            }
        }
        self.irq_changed = true;
    }

    fn write_timer_data(&mut self, i: usize, v: u8, now_hc: u64) {
        let t = &mut self.timers[i];
        t.reload = v;
        if t.ctrl & 0x0F == 0 {
            // Stopped: the counter is loaded too.
            t.counter = t.reload_val();
        } else if t.delay_mode() {
            // Running: only the reload value changes; keep the anchor.
            let cur = t.value_at(now_hc);
            let p = t.period();
            let n = (now_hc - t.start.min(now_hc)) / p;
            t.start += n * p;
            t.counter = cur;
        }
        self.irq_changed = true;
    }

    // ---------------------------------------------------------------
    // USART (keyboard)
    // ---------------------------------------------------------------

    /// True if the receiver can accept a byte now.
    pub fn rx_ready(&self) -> bool {
        self.rsr & 0x01 != 0 && self.rsr & 0x80 == 0
    }

    /// Deliver a byte from the keyboard.
    pub fn receive(&mut self, b: u8) {
        self.rx_data = b;
        self.rsr |= 0x80;
        self.request(CH_RX_FULL);
    }

    // ---------------------------------------------------------------
    // Register access (register index 0..=0x17, i.e. (addr - $E88001) / 2)
    // ---------------------------------------------------------------

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn read(&mut self, reg: u32, now: u64) -> u8 {
        let now_hc = now * 2;
        match reg {
            0x00 => (self.gpip_in & !self.ddr) | (self.gpdr & self.ddr),
            0x01 => self.aer,
            0x02 => self.ddr,
            0x03 => (self.ier >> 8) as u8,
            0x04 => self.ier as u8,
            0x05 => (self.ipr >> 8) as u8,
            0x06 => self.ipr as u8,
            0x07 => (self.isr >> 8) as u8,
            0x08 => self.isr as u8,
            0x09 => (self.imr >> 8) as u8,
            0x0A => self.imr as u8,
            0x0B => self.vr,
            0x0C => self.timers[0].ctrl,
            0x0D => self.timers[1].ctrl,
            0x0E => (self.timers[2].ctrl << 4) | (self.timers[3].ctrl & 7),
            0x0F..=0x12 => {
                let i = (reg - 0x0F) as usize;
                self.timers[i].value_at(now_hc) as u8
            }
            0x13 => self.scr,
            0x14 => self.ucr,
            0x15 => self.rsr,
            0x16 => self.tsr,
            0x17 => {
                self.rsr &= !0x80;
                self.rx_data
            }
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, reg: u32, v: u8, now: u64) {
        let now_hc = now * 2;
        match reg {
            0x00 => self.gpdr = v,
            0x01 => {
                self.aer = v;
                self.check_edges();
            }
            0x02 => self.ddr = v,
            0x03 => {
                self.settle(now_hc);
                self.ier = (self.ier & 0x00FF) | ((v as u16) << 8);
                self.ipr &= self.ier;
                self.irq_changed = true;
            }
            0x04 => {
                self.settle(now_hc);
                self.ier = (self.ier & 0xFF00) | v as u16;
                self.ipr &= self.ier;
                self.irq_changed = true;
            }
            0x05 => {
                self.ipr &= ((v as u16) << 8) | 0x00FF;
                self.irq_changed = true;
            }
            0x06 => {
                self.ipr &= 0xFF00 | v as u16;
                self.irq_changed = true;
            }
            0x07 => {
                self.isr &= ((v as u16) << 8) | 0x00FF;
                self.irq_changed = true;
            }
            0x08 => {
                self.isr &= 0xFF00 | v as u16;
                self.irq_changed = true;
            }
            0x09 => {
                self.imr = (self.imr & 0x00FF) | ((v as u16) << 8);
                self.irq_changed = true;
            }
            0x0A => {
                self.imr = (self.imr & 0xFF00) | v as u16;
                self.irq_changed = true;
            }
            0x0B => {
                self.vr = v;
                if v & 0x08 == 0 {
                    self.isr = 0;
                }
                self.irq_changed = true;
            }
            0x0C => self.write_timer_ctrl(0, v, now_hc),
            0x0D => self.write_timer_ctrl(1, v, now_hc),
            0x0E => {
                self.write_timer_ctrl(2, (v >> 4) & 7, now_hc);
                self.write_timer_ctrl(3, v & 7, now_hc);
            }
            0x0F..=0x12 => self.write_timer_data((reg - 0x0F) as usize, v, now_hc),
            0x13 => self.scr = v,
            0x14 => self.ucr = v,
            0x15 => {
                self.rsr = (self.rsr & 0xFE) | (v & 0x01);
                if v & 0x01 == 0 {
                    self.rsr &= !0x80;
                }
            }
            0x16 => self.tsr = (self.tsr & 0xFE) | (v & 0x01) | 0x80,
            0x17 => {
                // Byte to the keyboard; transmission completes immediately.
                if self.tx_count < self.tx_log.len() {
                    self.tx_log[self.tx_count] = v;
                    self.tx_count += 1;
                }
                self.tsr |= 0x80;
                self.request(CH_TX_EMPTY);
            }
            _ => {}
        }
    }

    /// Debug summary of the timer setup.
    pub fn debug_regs(&self) -> [u8; 12] {
        [
            self.timers[0].ctrl,
            self.timers[1].ctrl,
            (self.timers[2].ctrl << 4) | self.timers[3].ctrl,
            self.timers[0].reload,
            self.timers[1].reload,
            self.timers[2].reload,
            self.timers[3].reload,
            (self.ier >> 8) as u8,
            self.ier as u8,
            (self.imr >> 8) as u8,
            self.imr as u8,
            self.vr,
        ]
    }
}

impl Default for Mfp {
    fn default() -> Self {
        Self::new()
    }
}

// Silence unused warnings for channel constants kept for documentation.
const _: [u8; 6] = [CH_GPIP0, CH_GPIP3, CH_GPIP4, CH_GPIP6, CH_GPIP7, CH_TIMER_B];

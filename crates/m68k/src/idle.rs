//! Skipping of idle loops.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Programs often wait for an interrupt handler or a device in a short loop
//! that only reads memory, e.g. `cmp.w flag,d1 / bcc / moveq / bra`. While
//! nothing changes, every pass is the same, so [`Cpu::run`] can advance the
//! clock by whole passes instead of executing them. The result is exactly
//! the same as without skipping: the last, incomplete pass before the end of
//! the slice (or before a value may change) is executed normally.
//!
//! How a loop qualifies:
//! 1. the same short backward branch was taken a few times in a row;
//! 2. one pass is watched: it stays inside the loop, uses only instructions
//!    from a list that cannot write to memory or to address registers, and
//!    reads only where [`Bus::stable_until`] promises a constant value;
//! 3. all registers and flags are the same after that pass.

use crate::{Bus, Cpu};

/// Longest loop looked at (bytes from the target to the branch).
const MAX_BYTES: u32 = 32;
/// Longest watched pass (instructions).
const MAX_STEPS: u32 = 10;
/// Times the branch is taken in a row before the first look.
const FIRST_LOOK: u32 = 2;
/// Times it is taken before another look at a loop that did not qualify
/// (counting and copying loops).
const RETRY: u32 = 250;
/// Answer of `Bus::stable_until`: do not skip.
const NO: (u32, bool) = (0, false);

#[derive(Clone)]
pub(crate) struct Idle {
    pub(crate) watching: bool,
    /// Instructions seen in the watched pass (0 = not started).
    steps: u32,
    /// Slice cycle at the start of the pass.
    start: u32,
    /// Reads of the pass are constant up to this slice cycle.
    until: u32,
    /// Execute one whole pass after skipping (see `Bus::stable_until`).
    repeat: bool,
    regs: [u32; 16],
    sr: u16,
    /// Cycles skipped so far (statistics).
    skipped: u64,
}

impl Idle {
    pub(crate) const fn new() -> Self {
        Idle { watching: false, steps: 0, start: 0, until: 0, repeat: false, regs: [0; 16], sr: 0, skipped: 0 }
    }
}

impl Cpu {
    /// Cycles of idle loops skipped since the CPU was created.
    pub fn idle_cycles(&self) -> u64 {
        self.idle.skipped
    }

    /// Called for every taken BRA/Bcc. `d8` is the 8-bit displacement field.
    #[inline(always)]
    pub(crate) fn note_loop(&mut self, d8: u32, target: u32) {
        if d8 >= 0x100 - MAX_BYTES {
            if target == self.loop_pc {
                self.loop_count = self.loop_count.wrapping_sub(1);
                if self.loop_count == 0 {
                    self.idle.watching = true;
                    // Enter the rare path of `run` before the next instruction.
                    self.irq_dirty = true;
                }
            } else {
                self.loop_pc = target;
                self.loop_count = FIRST_LOOK;
            }
        }
    }

    /// Stop watching and look again the next time the branch is taken.
    pub(crate) fn idle_restart(&mut self) {
        self.idle.watching = false;
        self.idle.steps = 0;
        self.loop_count = 1;
    }

    fn idle_give_up(&mut self) {
        self.idle.watching = false;
        self.idle.steps = 0;
        self.loop_count = RETRY;
    }

    /// Before each instruction of a watched pass (at `self.pc`).
    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub(crate) fn idle_step<B: Bus>(&mut self, bus: &mut B, lim: u32) {
        let now = self.slice_cycles;
        if self.pc == self.loop_pc {
            if self.idle.steps > 0 {
                let same = self.idle.sr == self.sr && self.idle.regs[..8] == self.d && self.idle.regs[8..] == self.a;
                if !same {
                    return self.idle_give_up();
                }
                let pass = now.wrapping_sub(self.idle.start);
                let end = self.idle.until.min(lim);
                if end > now && pass > 0 {
                    // Whole passes that end before `end`.
                    let n = ((end - now - 1) / pass).saturating_sub(self.idle.repeat as u32);
                    self.slice_cycles = now + n * pass;
                    self.idle.skipped += (n * pass) as u64;
                }
                return self.idle_restart();
            }
            self.idle.start = now;
            self.idle.until = u32::MAX;
            self.idle.repeat = false;
            self.idle.regs[..8].copy_from_slice(&self.d);
            self.idle.regs[8..].copy_from_slice(&self.a);
            self.idle.sr = self.sr;
        }
        let inside = self.pc.wrapping_sub(self.loop_pc) <= MAX_BYTES;
        let (until, repeat) = if inside && self.idle.steps < MAX_STEPS { self.read_only_until(bus) } else { NO };
        if until <= now {
            return self.idle_give_up();
        }
        self.idle.until = self.idle.until.min(until);
        self.idle.repeat |= repeat;
        self.idle.steps += 1;
        self.irq_dirty = true; // look at the next instruction, too
    }

    /// If the instruction at `pc` cannot change anything but data registers
    /// and flags, how long its read is constant; else `NO`.
    fn read_only_until<B: Bus>(&self, bus: &B) -> (u32, bool) {
        const ANY: (u32, bool) = (u32::MAX, false);
        let pc = self.pc;
        let word = |off: u32| bus.try_read_word_fast(pc.wrapping_add(off) & 0xFF_FFFF).map(|w| w as u32);
        if pc & 1 != 0 {
            return NO;
        }
        let Some(op) = word(0) else { return NO };
        let size_field = (op >> 6) & 3;
        let size = 1 << size_field; // 1, 2, 4 (8 = not a size)
        let imm_bytes = if size == 4 { 4 } else { 2 };
        // (operand size, offset of the EA extension words, tested bit)
        let (size, ext, bit) = match op >> 12 {
            // ANDI #,Dn / CMPI #,<ea> / BTST #,<ea> / BTST Dn,<ea>
            0x0 => match op & 0xFFC0 {
                0x0200 | 0x0240 | 0x0280 if op & 0x38 == 0 => return ANY,
                0x0C00 | 0x0C40 | 0x0C80 => (size, 2 + imm_bytes, None),
                0x0800 if op & 0x38 != 0 => match word(2) {
                    Some(n) => (1, 4, Some(n & 7)),
                    None => return NO,
                },
                0x0800 => return ANY,
                _ if op & 0x01C0 == 0x0100 && op & 0x38 != 0x08 => (1, 2, None),
                _ => return NO,
            },
            // MOVE <ea>,Dn
            0x1 if op & 0x01C0 == 0 => (1, 2, None),
            0x2 if op & 0x01C0 == 0 => (4, 2, None),
            0x3 if op & 0x01C0 == 0 => (2, 2, None),
            // NOP / TST <ea>
            0x4 if op == 0x4E71 => return ANY,
            0x4 if op & 0xFF00 == 0x4A00 && size < 8 => (size, 2, None),
            // BRA, Bcc (short), not BSR. Leaving the loop ends the watch.
            0x6 => return if op & 0x0F00 != 0x0100 && op & 0xFF != 0 { ANY } else { NO },
            0x7 if op & 0x0100 == 0 => return ANY,
            // OR / SUB / CMP / AND / ADD <ea>,Dn
            0x8 | 0x9 | 0xB..=0xD if op & 0x0100 == 0 && size < 8 => (size, 2, None),
            _ => return NO,
        };
        let disp = |off: u32| word(off).map(|w| w as u16 as i16 as i32 as u32);
        let reg = (op & 7) as usize;
        let addr = match (op >> 3) & 7 {
            0 | 1 => return ANY,
            2 => Some(self.a[reg]),
            5 => disp(ext).map(|d| self.a[reg].wrapping_add(d)),
            7 => match reg {
                0 => disp(ext),
                1 => word(ext).zip(word(ext + 2)).map(|(h, l)| h << 16 | l),
                2 => disp(ext).map(|d| pc.wrapping_add(ext).wrapping_add(d)),
                4 => return ANY,
                _ => None,
            },
            _ => None,
        };
        match addr {
            Some(a) => bus.stable_until(a & 0xFF_FFFF, size, bit, self.slice_cycles),
            None => NO,
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use crate::{Bus, BusError, Cpu};
    use std::{vec, vec::Vec};

    /// 64 KB of RAM and a status byte at $E88001 whose bit 7 follows the
    /// clock, as the H-SYNC input of the MFP does.
    struct Ram {
        mem: Vec<u8>,
        skip: bool,
        base: u64,
        span: u32,
        latch: u8,
    }

    const PERIOD: u64 = 317;
    const HIGH: u64 = 40;

    impl Ram {
        fn status(&self, delta: u32) -> u8 {
            let high = (self.base + delta as u64) % PERIOD < HIGH;
            0x10 | if high { 0x80 } else { 0 }
        }
    }

    impl Bus for Ram {
        fn read_byte(&mut self, addr: u32) -> Result<u8, BusError> {
            self.mem.get(addr as usize).copied().ok_or(BusError)
        }
        fn read_word(&mut self, addr: u32) -> Result<u16, BusError> {
            Ok(((self.read_byte(addr)? as u16) << 8) | self.read_byte(addr + 1)? as u16)
        }
        fn write_byte(&mut self, addr: u32, val: u8) -> Result<(), BusError> {
            *self.mem.get_mut(addr as usize).ok_or(BusError)? = val;
            Ok(())
        }
        fn write_word(&mut self, addr: u32, val: u16) -> Result<(), BusError> {
            self.write_byte(addr, (val >> 8) as u8)?;
            self.write_byte(addr + 1, val as u8)
        }
        fn read_byte_at(&mut self, addr: u32, delta: u32) -> Result<u8, BusError> {
            if addr == 0xE88001 {
                self.latch = self.status(delta);
                return Ok(self.latch);
            }
            self.read_byte(addr)
        }
        fn start_slice(&mut self, base: u64, span: u32) {
            self.base = base;
            self.span = span;
        }
        fn slice_limit(&self) -> u32 {
            self.span
        }
        fn try_read_word_fast(&self, addr: u32) -> Option<u16> {
            let a = addr as usize;
            Some(((*self.mem.get(a)? as u16) << 8) | *self.mem.get(a + 1)? as u16)
        }
        fn stable_until(&self, addr: u32, size: u32, bit: Option<u32>, delta: u32) -> (u32, bool) {
            if !self.skip {
                (0, false)
            } else if addr as usize + size as usize <= self.mem.len() {
                (u32::MAX, false)
            } else if addr == 0xE88001 && bit.is_some_and(|b| b != 7) {
                (u32::MAX, true)
            } else if addr == 0xE88001 {
                let t = (self.base + delta as u64) % PERIOD;
                let left = if t < HIGH { HIGH - t } else { PERIOD - t };
                (delta + left as u32, true)
            } else {
                (0, false)
            }
        }
    }

    /// Run `code` at $1000 with and without skipping, in slices of varying
    /// length, changing the word at $2000 now and then. Everything visible
    /// must be the same after every slice. Returns the cycles skipped.
    fn compare(code: &[u16]) -> u64 {
        let new = |skip| {
            let mut mem = vec![0u8; 0x10000];
            for (i, w) in code.iter().enumerate() {
                mem[0x1000 + i * 2..][..2].copy_from_slice(&w.to_be_bytes());
            }
            let mut cpu = Cpu::new();
            cpu.pc = 0x1000;
            cpu.a[0] = 0x2000;
            cpu.a[1] = 0xE88001;
            cpu.a[7] = 0x8000;
            cpu.d[1] = 5;
            (cpu, Ram { mem, skip, base: 0, span: 0, latch: 0 })
        };
        let (mut c1, mut b1) = new(false);
        let (mut c2, mut b2) = new(true);
        let mut seed = 12345u32;
        for slice in 0..3000u32 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let len = 1 + (seed >> 16) % 2500;
            if slice % 5 == 4 {
                let v = (seed >> 8) as u16 & 0xF;
                b1.write_word(0x2000, v).unwrap();
                b2.write_word(0x2000, v).unwrap();
            }
            let until = c1.cycles + len as u64;
            c1.run(&mut b1, until);
            c2.run(&mut b2, until);
            assert_eq!(
                (c1.cycles, c1.pc, c1.d, c1.a, c1.sr(), b1.latch),
                (c2.cycles, c2.pc, c2.d, c2.a, c2.sr(), b2.latch),
                "slice {slice}"
            );
            assert!(b1.mem == b2.mem);
        }
        assert_eq!(c1.idle_cycles(), 0);
        c2.idle_cycles()
    }

    #[test]
    fn waiting_for_a_variable() {
        // loop: cmp.w $2000,d1 / bcc.s next / moveq #1,d0 / bra.s loop
        // next: addq.w #1,d7 / clr.w (a0) / bra.s loop
        let n = compare(&[0xB278, 0x2000, 0x6404, 0x7001, 0x60F6, 0x5247, 0x4250, 0x60F0]);
        // (the variable is above 5 about half of the time)
        assert!(n > 100_000, "{n}");
        // tst.w (a0) / beq.s loop / subq.w #1,(a0) / bra.s loop
        assert!(compare(&[0x4A50, 0x67FC, 0x5350, 0x60F8]) > 100_000);
        // Until enough time has passed: move.w (a0),d0 / sub.w d1,d0 /
        // cmpi.w #4,d0 / bls.s loop / addq.w #1,d7 / clr.w (a0) / bra.s loop
        assert!(compare(&[0x3010, 0x9041, 0x0C40, 0x0004, 0x63F6, 0x5247, 0x4250, 0x60F0]) > 100_000);
    }

    #[test]
    fn waiting_for_a_device() {
        // btst #4,(a1) / bne.s loop: this bit never changes.
        assert!(compare(&[0x0811, 0x0004, 0x66FA]) > 100_000);
        // Both edges of bit 7: btst #7,(a1) / beq.s / btst #7,(a1) / bne.s
        // / addq.w #1,d7 / bra.s loop
        assert!(compare(&[0x0811, 0x0007, 0x67FA, 0x0811, 0x0007, 0x66FA, 0x5247, 0x60F0]) > 100_000);
        // tst.b (a1) / bmi.s / tst.b (a1) / bpl.s / addq.w / bra.s
        assert!(compare(&[0x4A11, 0x6BFC, 0x4A11, 0x6AFC, 0x5247, 0x60F4]) > 100_000);
    }

    #[test]
    fn loops_that_do_something_are_never_skipped() {
        // addq.l #1,d0 / bra.s loop
        assert_eq!(compare(&[0x5280, 0x60FC]), 0);
        // tst.w (a0) / addq.l #1,d0 / bra.s loop
        assert_eq!(compare(&[0x4A50, 0x5280, 0x60FA]), 0);
        // move.w d0,(a0) / bra.s loop
        assert_eq!(compare(&[0x3080, 0x60FC]), 0);
        // not.w (a0) / bra.s loop
        assert_eq!(compare(&[0x4650, 0x60FC]), 0);
        // exg d0,d1 / tst.w (a0) / bra.s loop
        assert_eq!(compare(&[0xC141, 0x4A50, 0x60FA]), 0);
        // move.w (a0)+,d0 / subq.l #2,a0 / bra.s loop
        assert_eq!(compare(&[0x3018, 0x5588, 0x60FA]), 0);
        // add.w d1,d0 / bra.s loop
        assert_eq!(compare(&[0xD041, 0x60FC]), 0);
        // sub.w (a0),d0 / or.w d1,d0 / addq.w #1,d0 / bra.s loop
        assert_eq!(compare(&[0x9050, 0x8041, 0x5240, 0x60F8]), 0);
        // tst.b $E90000 (unknown to the bus here: a bus error loop is fine,
        // but it must not count as idle)
        assert_eq!(compare(&[0x4A39, 0x00E9, 0x0000, 0x60F8]), 0);
    }
}

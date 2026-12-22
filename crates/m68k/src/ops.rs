//! Instruction decode and execution.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::ea::*;
use crate::{vector, Bus, Cpu, Size, FLAG_C, FLAG_N, FLAG_V, FLAG_X, FLAG_Z, R, SR_S, WORD_CHECK};

/// Bit `nzvc` (`sr & 15`, with C=1, V=2, Z=4, N=8) gives the condition result.
#[cfg_attr(target_arch = "xtensa", link_section = ".data")]
static CC_MASK: [u16; 16] = [
    0xFFFF, // 0: T
    0x0000, // 1: F
    0x0505, // 2: HI (!C && !Z)
    0xFAFA, // 3: LS (C || Z)
    0x5555, // 4: CC (!C)
    0xAAAA, // 5: CS (C)
    0x0F0F, // 6: NE (!Z)
    0xF0F0, // 7: EQ (Z)
    0x3333, // 8: VC (!V)
    0xCCCC, // 9: VS (V)
    0x00FF, // 10: PL (!N)
    0xFF00, // 11: MI (N)
    0xCC33, // 12: GE (N == V)
    0x33CC, // 13: LT (N != V)
    0x0C03, // 14: GT (!Z && N == V)
    0xF3FC, // 15: LE (Z || N != V)
];

// `Alu` as a const parameter.
const ALU_OR: u32 = 0;
const ALU_AND: u32 = 1;
const ALU_SUB: u32 = 2;
const ALU_ADD: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Alu {
    Or,
    And,
    Eor,
    Add,
    Sub,
}

/// Bits that are set in a word (the ESP32-S3 has no instruction for it).
#[inline(always)]
fn ones(mask: u32) -> u32 {
    let m = mask - (mask >> 1 & 0x5555);
    let m = (m & 0x3333) + (m >> 2 & 0x3333);
    let m = (m + (m >> 4)) & 0x0F0F;
    (m + (m >> 8)) & 31
}

/// N and Z of `r`, and V from bit 31 of `v`, for operands shifted to the top.
#[inline(always)]
fn top_flags(r: u32, v: u32) -> u32 {
    let nv = ((r >> 28) & FLAG_N as u32) | ((v >> 30) & FLAG_V as u32);
    if r == 0 {
        nv | FLAG_Z as u32
    } else {
        nv
    }
}

impl Cpu {
    // =================================================================
    // Flag helpers
    // =================================================================

    #[inline(always)]
    fn nz(&mut self, res: u32, size: Size) {
        let mut ccr = self.sr & FLAG_X;
        if res & size.msb() != 0 {
            ccr |= FLAG_N;
        }
        if res & size.mask() == 0 {
            ccr |= FLAG_Z;
        }
        self.sr = (self.sr & 0xFF00) | ccr;
    }

    #[inline(always)]
    fn add_core(&mut self, src: u32, dst: u32, x: u32, size: Size, addx: bool) -> u32 {
        if !addx {
            // Work in the top bits, where the carry falls out by itself.
            let sh = 32 - size.bits();
            let (s, d) = (src << sh, dst << sh);
            let r = d.wrapping_add(s);
            let mut ccr = top_flags(r, (s ^ r) & (d ^ r));
            if r < s {
                ccr |= (FLAG_C | FLAG_X) as u32;
            }
            self.sr = (self.sr & 0xFF00) | ccr as u16;
            return r >> sh;
        }
        let m = size.mask();
        let msb = size.msb();
        let res = dst.wrapping_add(src).wrapping_add(x) & m;
        let carry_bits = (src & dst) | (!res & (src | dst));
        let ovf_bits = !(src ^ dst) & (src ^ res);
        let c = (carry_bits & msb) != 0;
        let v = (ovf_bits & msb) != 0;
        let mut ccr = 0;
        if c {
            ccr |= FLAG_C | FLAG_X;
        }
        if v {
            ccr |= FLAG_V;
        }
        if res & msb != 0 {
            ccr |= FLAG_N;
        }
        if res == 0 {
            ccr |= if addx { self.sr & FLAG_Z } else { FLAG_Z };
        }
        self.sr = (self.sr & 0xFF00) | ccr;
        res
    }

    #[inline(always)]
    fn sub_core(&mut self, src: u32, dst: u32, x: u32, size: Size, mode: SubMode) -> u32 {
        if !matches!(mode, SubMode::Subx) {
            let sh = 32 - size.bits();
            let (s, d) = (src << sh, dst << sh);
            let r = d.wrapping_sub(s);
            let mut ccr = top_flags(r, (s ^ d) & (d ^ r));
            if matches!(mode, SubMode::Cmp) {
                ccr |= (self.sr & FLAG_X) as u32 | (d < s) as u32;
            } else if d < s {
                ccr |= (FLAG_C | FLAG_X) as u32;
            }
            self.sr = (self.sr & 0xFF00) | ccr as u16;
            return r >> sh;
        }
        let m = size.mask();
        let msb = size.msb();
        let res = dst.wrapping_sub(src).wrapping_sub(x) & m;
        let borrow_bits = (!dst & src) | (res & (!dst | src));
        let ovf_bits = (dst ^ src) & (dst ^ res);
        let c = (borrow_bits & msb) != 0;
        let v = (ovf_bits & msb) != 0;
        let mut ccr = 0;
        if c {
            ccr |= FLAG_C;
        }
        if v {
            ccr |= FLAG_V;
        }
        if res & msb != 0 {
            ccr |= FLAG_N;
        }
        match mode {
            SubMode::Sub => {
                if c {
                    ccr |= FLAG_X;
                }
                if res == 0 {
                    ccr |= FLAG_Z;
                }
            }
            SubMode::Cmp => {
                ccr |= self.sr & FLAG_X;
                if res == 0 {
                    ccr |= FLAG_Z;
                }
            }
            SubMode::Subx => {
                if c {
                    ccr |= FLAG_X;
                }
                if res == 0 {
                    ccr |= self.sr & FLAG_Z;
                }
            }
        }
        self.sr = (self.sr & 0xFF00) | ccr;
        res
    }

    #[inline(always)]
    fn alu(&mut self, kind: Alu, src: u32, dst: u32, size: Size) -> u32 {
        match kind {
            Alu::Or => {
                let r = (src | dst) & size.mask();
                self.logic_flags(r, size);
                r
            }
            Alu::And => {
                let r = (src & dst) & size.mask();
                self.logic_flags(r, size);
                r
            }
            Alu::Eor => {
                let r = (src ^ dst) & size.mask();
                self.logic_flags(r, size);
                r
            }
            Alu::Add => self.add_core(src, dst, 0, size, false),
            Alu::Sub => self.sub_core(src, dst, 0, size, SubMode::Sub),
        }
    }

    /// N and Z from the result, V and C cleared, X unchanged.
    #[inline(always)]
    fn logic_flags(&mut self, res: u32, size: Size) {
        self.nz(res, size);
    }

    #[inline(always)]
    pub(crate) fn cond(&self, cc: u32) -> bool {
        ((CC_MASK[(cc & 15) as usize] >> (self.sr & 15)) & 1) != 0
    }

    // =================================================================
    // Exceptions raised by instructions
    // =================================================================

    #[cold]
    fn illegal<B: Bus>(&mut self, bus: &mut B) -> R<()> {
        let pc = self.instr_pc;
        self.exception(bus, vector::ILLEGAL, pc, 34);
        Ok(())
    }

    #[cold]
    fn privilege<B: Bus>(&mut self, bus: &mut B) -> R<()> {
        let pc = self.instr_pc;
        self.exception(bus, vector::PRIVILEGE, pc, 34);
        Ok(())
    }

    /// Jump: set PC; an odd target raises an address error on the prefetch.
    /// `stacked` is the PC value the 68000 stacks in that case.
    #[inline(always)]
    fn jump_to(&mut self, target: u32, stacked: u32) -> R<()> {
        if target & 1 != 0 {
            return Err(self.jump_fault(target, stacked, None));
        }
        self.pc = target;
        Ok(())
    }

    /// Jump that reports `ae_acc` cycles before the fault if the target is odd.
    #[inline(always)]
    fn jump_timed(&mut self, target: u32, stacked: u32, ae_acc: u32) -> R<()> {
        if target & 1 != 0 {
            return Err(self.jump_fault(target, stacked, Some(ae_acc)));
        }
        self.pc = target;
        Ok(())
    }

    #[cold]
    fn jump_fault(&mut self, target: u32, stacked: u32, ae_acc: Option<u32>) -> crate::Abort {
        let a = self.addr_fault(target, true, true);
        self.fault.pc = stacked;
        self.pc = target;
        if let Some(n) = ae_acc {
            self.acc = n;
        }
        a
    }

    #[inline(always)]
    fn jump(&mut self, target: u32) -> R<()> {
        let stacked = self.instr_pc.wrapping_add(2);
        self.jump_to(target, stacked)
    }

    // =================================================================
    // Decode
    // =================================================================

    #[inline(always)]
    pub(crate) fn exec<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        debug_assert!(op <= 0xFFFF);
        match op >> 12 {
            0x0 => self.group0(bus, op),
            0x1 => self.op_move::<0, _>(bus, op),
            0x2 => self.op_move::<2, _>(bus, op),
            0x3 if op & 0x1F8 == 0x0C0 => self.move_word_up(bus, op),
            0x3 => self.op_move::<1, _>(bus, op),
            0x4 => self.group4(bus, op),
            0x5 => self.group5(bus, op),
            0x6 => self.op_bcc(bus, op),
            0x7 => self.op_moveq(bus, op),
            0x8 if op & 0x1C0 < 0xC0 => self.op_alu_dn::<ALU_OR, _>(bus, op),
            0x9 if op & 0x1C0 < 0xC0 => self.op_alu_dn::<ALU_SUB, _>(bus, op),
            0xB if op & 0x1C0 < 0xC0 => self.op_cmp(bus, op),
            0xC if op & 0x1C0 < 0xC0 => self.op_alu_dn::<ALU_AND, _>(bus, op),
            0xD if op & 0x1C0 < 0xC0 => self.op_alu_dn::<ALU_ADD, _>(bus, op),
            0x8 => self.group8(bus, op),
            0x9 => self.group9d(bus, op, Alu::Sub),
            0xA => {
                let pc = self.instr_pc;
                self.exception(bus, vector::LINE_A, pc, 34);
                Ok(())
            }
            0xB => self.group_b(bus, op),
            0xC => self.group_c(bus, op),
            0xD if op & 0x1F8 == 0x180 => {
                self.addx_long(op);
                Ok(())
            }
            0xD => self.group9d(bus, op, Alu::Add),
            0xE => self.group_e(bus, op),
            0xF => {
                let pc = self.instr_pc;
                self.exception(bus, vector::LINE_F, pc, 34);
                Ok(())
            }
            // SAFETY: opcodes are 16-bit values, so `op >> 12` is 0..=15.
            _ => unsafe { core::hint::unreachable_unchecked() },
        }
    }

    // =================================================================
    // Group 0: immediate, bit operations, MOVEP
    // =================================================================

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn group0<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let mode = (op >> 3) & 7;
        if op & 0x0100 != 0 {
            if mode == 1 {
                return self.op_movep(bus, op);
            }
            let bit = self.d[((op >> 9) & 7) as usize];
            return self.op_bit(bus, op, Some(bit));
        }
        match (op >> 9) & 7 {
            4 => self.op_bit(bus, op, None),
            7 => self.illegal(bus),
            kind => self.op_imm(bus, op, kind),
        }
    }

    fn op_imm<B: Bus>(&mut self, bus: &mut B, op: u32, kind: u32) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let sz = (op >> 6) & 3;
        // ORI/ANDI/EORI to CCR and SR.
        if mode == 7 && reg == 4 && matches!(kind, 0 | 1 | 5) {
            return match sz {
                0 => {
                    let imm = self.fetch16(bus)? as u16 & 0x1F;
                    let ccr = self.ccr();
                    let v = match kind {
                        0 => ccr | imm,
                        1 => ccr & imm,
                        _ => ccr ^ imm,
                    };
                    self.set_ccr(v);
                    self.add_cycles(20);
                    Ok(())
                }
                1 => {
                    if !self.supervisor() {
                        return self.privilege(bus);
                    }
                    let imm = self.fetch16(bus)? as u16;
                    let sr = self.sr();
                    let v = match kind {
                        0 => sr | imm,
                        1 => sr & imm,
                        _ => sr ^ imm,
                    };
                    self.set_sr(v);
                    self.add_cycles(20);
                    Ok(())
                }
                _ => self.illegal(bus),
            };
        }
        let size = match Size::from_bits(sz) {
            Some(s) => s,
            None => return self.illegal(bus),
        };
        if !ea_ok(mode, reg, DATA_ALT) {
            return self.illegal(bus);
        }
        let imm = match size {
            Size::Byte => self.fetch16(bus)? as u32 & 0xFF,
            Size::Word => self.fetch16(bus)? as u32,
            Size::Long => self.fetch32(bus)?,
        };
        let ea = self.ea(bus, mode, reg, size)?;
        let dst = self.read_ea(bus, ea, size)?;
        let et = ea_time(mode, reg, size);
        if kind == 6 {
            // CMPI
            self.sub_core(imm, dst, 0, size, SubMode::Cmp);
            self.add_cycles(if mode == 0 {
                if size.is_long() {
                    14
                } else {
                    8
                }
            } else if size.is_long() {
                12 + et
            } else {
                8 + et
            });
            return Ok(());
        }
        let k = match kind {
            0 => Alu::Or,
            1 => Alu::And,
            2 => Alu::Sub,
            3 => Alu::Add,
            _ => Alu::Eor,
        };
        let res = self.alu(k, imm, dst, size);
        self.write_ea(bus, ea, size, res)?;
        self.add_cycles(if mode == 0 {
            if size.is_long() {
                16
            } else {
                8
            }
        } else if size.is_long() {
            20 + et
        } else {
            12 + et
        });
        Ok(())
    }

    /// BTST/BCHG/BCLR/BSET. `dynamic` is the bit number register value for
    /// the Dn form, or None for the immediate form.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn op_bit<B: Bus>(&mut self, bus: &mut B, op: u32, dynamic: Option<u32>) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let kind = (op >> 6) & 3;
        let class = if kind == 0 {
            if dynamic.is_some() {
                DATA
            } else {
                DATA & !M_IMM
            }
        } else {
            DATA_ALT
        };
        if !ea_ok(mode, reg, class) {
            return self.illegal(bus);
        }
        let bitnum = match dynamic {
            Some(b) => b,
            None => self.fetch16(bus)? as u32,
        };
        if mode == 0 {
            let n = bitnum & 31;
            let r = reg as usize;
            let v = self.d[r];
            self.set_flag(FLAG_Z, (v >> n) & 1 == 0);
            let m = 1u32 << n;
            match kind {
                1 => self.d[r] = v ^ m,
                2 => self.d[r] = v & !m,
                3 => self.d[r] = v | m,
                _ => {}
            }
            let low = n < 16;
            self.add_cycles(match (kind, dynamic.is_some()) {
                (0, true) => 6,
                (0, false) => 10,
                (2, true) => {
                    if low {
                        8
                    } else {
                        10
                    }
                }
                (2, false) => {
                    if low {
                        12
                    } else {
                        14
                    }
                }
                (_, true) => {
                    if low {
                        6
                    } else {
                        8
                    }
                }
                (_, false) => {
                    if low {
                        10
                    } else {
                        12
                    }
                }
            });
            return Ok(());
        }
        let n = bitnum & 7;
        let ea = self.ea(bus, mode, reg, Size::Byte)?;
        let v = self.read_ea(bus, ea, Size::Byte)?;
        self.set_flag(FLAG_Z, (v >> n) & 1 == 0);
        let m = 1u32 << n;
        let et = ea_time(mode, reg, Size::Byte);
        if kind == 0 {
            self.add_cycles(if dynamic.is_some() {
                if mode == 7 && reg == 4 {
                    10
                } else {
                    4 + et
                }
            } else {
                8 + et
            });
            return Ok(());
        }
        let nv = match kind {
            1 => v ^ m,
            2 => v & !m,
            _ => v | m,
        };
        self.write_ea(bus, ea, Size::Byte, nv)?;
        self.add_cycles(if dynamic.is_some() { 8 + et } else { 12 + et });
        Ok(())
    }

    fn op_movep<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let dr = ((op >> 9) & 7) as usize;
        let ar = (op & 7) as usize;
        let disp = self.fetch16(bus)? as i16 as i32 as u32;
        let addr = self.a[ar].wrapping_add(disp);
        match (op >> 6) & 7 {
            4 => {
                let hi = self.read8(bus, addr)? as u32;
                let lo = self.read8(bus, addr.wrapping_add(2))? as u32;
                self.set_d(dr, Size::Word, (hi << 8) | lo);
                self.add_cycles(16);
            }
            5 => {
                let b0 = self.read8(bus, addr)? as u32;
                let b1 = self.read8(bus, addr.wrapping_add(2))? as u32;
                let b2 = self.read8(bus, addr.wrapping_add(4))? as u32;
                let b3 = self.read8(bus, addr.wrapping_add(6))? as u32;
                self.d[dr] = (b0 << 24) | (b1 << 16) | (b2 << 8) | b3;
                self.add_cycles(24);
            }
            6 => {
                let v = self.d[dr];
                self.write8(bus, addr, (v >> 8) as u8)?;
                self.write8(bus, addr.wrapping_add(2), v as u8)?;
                self.add_cycles(16);
            }
            _ => {
                let v = self.d[dr];
                self.write8(bus, addr, (v >> 24) as u8)?;
                self.write8(bus, addr.wrapping_add(2), (v >> 16) as u8)?;
                self.write8(bus, addr.wrapping_add(4), (v >> 8) as u8)?;
                self.write8(bus, addr.wrapping_add(6), v as u8)?;
                self.add_cycles(24);
            }
        }
        Ok(())
    }

    // =================================================================
    // MOVE / MOVEA / MOVEQ
    // =================================================================

    /// MOVE.W Dn,(Am)+: what fills lines dot by dot, and tables.
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn move_word_up<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let v = self.d[(op & 7) as usize];
        let r = ((op >> 9) & 7) as usize;
        let addr = self.a[r];
        if addr & WORD_CHECK != 0 || !bus.try_write_word_fast(addr, v as u16) {
            let place = if addr & WORD_CHECK == 0 { bus.low_bytes(addr, 1) } else { None };
            match place {
                Some(low) => low[0] = v as u8,
                None => return self.op_move::<1, _>(bus, op),
            }
        }
        self.a[r] = addr.wrapping_add(2);
        self.logic_flags(v & 0xFFFF, Size::Word);
        self.tick(4);
        self.add_cycles(8);
        Ok(())
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn op_move<const SZ: u8, B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let size = const {
            match SZ {
                0 => Size::Byte,
                1 => Size::Word,
                _ => Size::Long,
            }
        };
        let sm = (op >> 3) & 7;
        let sr = op & 7;
        let dm = (op >> 6) & 7;
        let dr = (op >> 9) & 7;
        let t = (SZ as usize) << 6;
        let src_cost = MOVE_SRC[t | (op & 63) as usize] as u32;
        let cost = src_cost + MOVE_DST[t | ((op >> 6) & 63) as usize] as u32;
        if cost >= MOVE_BAD {
            return self.illegal(bus);
        }
        let v = if sm == 3 {
            // (An)+ without a call: copy loops use it all the time.
            let addr = self.post_increment(sr, size);
            self.read_mem(bus, addr, size)?
        } else {
            self.read_operand(bus, sm, sr, size)?
        };
        if dm == 1 {
            self.a[dr as usize] = size.sext(v);
            self.add_cycles(cost);
            return Ok(());
        }
        if dm == 0 {
            self.set_d(dr as usize, size, v);
            self.logic_flags(v, size);
            self.add_cycles(cost);
            return Ok(());
        }
        if size == Size::Long && dm == 4 {
            // MOVE.L to -(An) writes the low word first, at An-2; a fault
            // leaves An unchanged.
            let r = dr as usize;
            self.note_ea(4, dr, Size::Long);
            let addr = self.a[r].wrapping_sub(4);
            self.logic_flags(v, size);
            self.tick(4);
            let res = self.write32_low_first(bus, addr, v);
            self.add_cycles(cost);
            if res.is_ok() {
                self.a[r] = addr;
            }
            return res;
        }
        let ea = if dm == 2 {
            self.note_ea(dm, dr, size);
            Ok(self.a[dr as usize])
        } else if dm == 3 {
            Ok(self.post_increment(dr, size))
        } else {
            self.ea_mem(bus, (dm << 3) | dr, size)
        };
        let addr = match ea {
            Ok(addr) => addr,
            Err(e) => {
                self.add_cycles(cost);
                return Err(e);
            }
        };
        let reg_src = sm < 2 || (sm == 7 && sr == 4);
        if size == Size::Long {
            // Compute MOVE.L flags once on the common non-faulting path, while
            // preserving exact intermediate pre-fault flags if the write faults
            // (SingleStepTests, MAME microcode).
            let r = self.write_mem(bus, addr, size, v);
            self.add_cycles(cost);
            return match r {
                Ok(()) => {
                    self.logic_flags(v, size);
                    Ok(())
                }
                Err(e) => {
                    match (dm, reg_src) {
                        (2 | 3, true) => {}
                        (2 | 3, false) | (7, false) if dm != 7 || dr == 1 => {
                            self.logic_flags(v & 0xFFFF, Size::Word);
                        }
                        (5 | 6, true) => {
                            let keep = self.sr & (FLAG_V | FLAG_C);
                            self.logic_flags(v, size);
                            self.sr |= keep;
                        }
                        _ => {
                            self.logic_flags(v, size);
                        }
                    }
                    Err(self.move_write_fault(bus, e, dm, dr, reg_src))
                }
            };
        }
        self.logic_flags(v, size);
        let r = self.write_mem(bus, addr, size, v);
        self.add_cycles(cost);
        match r {
            Ok(()) => Ok(()),
            Err(e) => Err(self.move_write_fault(bus, e, dm, dr, reg_src)),
        }
    }

    /// Adjust the fault state of a MOVE whose destination write failed.
    #[cold]
    fn move_write_fault<B: Bus>(
        &mut self,
        bus: &mut B,
        e: crate::Abort,
        dm: u32,
        dr: u32,
        reg_src: bool,
    ) -> crate::Abort {
        if dm == 7 && dr == 1 {
            if reg_src {
                // abs.L destination with a register source: no extra prefetch yet.
                self.fault.pc = self.fault.pc.wrapping_add(2);
            } else {
                // With a memory source the second address word is fetched
                // after the write.
                self.acc = self.acc.wrapping_sub(4);
            }
        }
        match dm {
            // (An)+: the increment is not committed.
            3 if (self.ea_info >> 8) != Size::Long as u32 => {
                let size = if self.ea_info >> 8 == 0 { Size::Byte } else { Size::Word };
                let r = dr as usize;
                self.a[r] = self.a[r].wrapping_sub(step_bytes(size, r));
            }
            // -(An): the next opcode has already been fetched into IR.
            4 => {
                if let Ok(next) = bus.read_word(self.pc & 0xFF_FFFE) {
                    self.ir = next;
                    self.fault.ir_override = true;
                }
                self.fault.pc = self.fault.pc.wrapping_add(2);
                self.tick(2);
            }
            _ => {}
        }
        e
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn op_moveq<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        if op & 0x0100 != 0 {
            return self.illegal(bus);
        }
        let v = op as u8 as i8 as i32 as u32;
        self.d[((op >> 9) & 7) as usize] = v;
        self.logic_flags(v, Size::Long);
        self.add_cycles(4);
        Ok(())
    }

    // =================================================================
    // Group 4: miscellaneous
    // =================================================================

    #[inline(always)]
    fn op_unary_g4<B: Bus>(&mut self, bus: &mut B, op: u32, mode: u32, reg: u32) -> R<()> {
        let size = match Size::from_bits(op >> 6) {
            Some(s) => s,
            None => return self.illegal(bus),
        };
        if !ea_ok(mode, reg, DATA_ALT) {
            return self.illegal(bus);
        }
        let ea = self.ea(bus, mode, reg, size)?;
        let dst = self.read_ea(bus, ea, size)?;
        let res = match (op >> 9) & 3 {
            0 => {
                let x = (self.sr & FLAG_X != 0) as u32;
                self.sub_core(dst, 0, x, size, SubMode::Subx)
            }
            1 => {
                self.sr = (self.sr & 0xFF00) | (self.sr & FLAG_X) | FLAG_Z;
                0
            }
            2 => self.sub_core(dst, 0, 0, size, SubMode::Sub),
            _ => {
                let r = !dst & size.mask();
                self.logic_flags(r, size);
                r
            }
        };
        self.write_ea(bus, ea, size, res)?;
        self.add_cycles(if mode == 0 {
            if size.is_long() {
                6
            } else {
                4
            }
        } else if size.is_long() {
            12 + ea_time(mode, reg, size)
        } else {
            8 + ea_time(mode, reg, size)
        });
        Ok(())
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn group4_cold<B: Bus>(&mut self, bus: &mut B, op: u32, mode: u32, reg: u32) -> R<()> {
        match (op >> 8) & 0xF {
            0x0 => {
                if op & 0x00C0 == 0x00C0 {
                    // MOVE from SR
                    if !ea_ok(mode, reg, DATA_ALT) {
                        return self.illegal(bus);
                    }
                    let sr = self.sr() as u32;
                    if mode == 0 {
                        self.set_d(reg as usize, Size::Word, sr);
                        self.add_cycles(6);
                        return Ok(());
                    }
                    let ea = self.ea(bus, mode, reg, Size::Word)?;
                    self.read_ea(bus, ea, Size::Word)?;
                    self.write_ea(bus, ea, Size::Word, sr)?;
                    self.add_cycles(8 + ea_time(mode, reg, Size::Word));
                    Ok(())
                } else {
                    // NEGX
                    self.op_unary_g4(bus, op, mode, reg)
                }
            }
            0x4 => {
                if op & 0x00C0 == 0x00C0 {
                    // MOVE to CCR
                    if !ea_ok(mode, reg, DATA) {
                        return self.illegal(bus);
                    }
                    let v = self.read_operand(bus, mode, reg, Size::Word)?;
                    self.set_ccr(v as u16);
                    self.add_cycles(12 + ea_time(mode, reg, Size::Word));
                    Ok(())
                } else {
                    // NEG
                    self.op_unary_g4(bus, op, mode, reg)
                }
            }
            0x6 => {
                if op & 0x00C0 == 0x00C0 {
                    // MOVE to SR
                    if !self.supervisor() {
                        return self.privilege(bus);
                    }
                    if !ea_ok(mode, reg, DATA) {
                        return self.illegal(bus);
                    }
                    let v = self.read_operand(bus, mode, reg, Size::Word)?;
                    self.set_sr(v as u16);
                    self.add_cycles(12 + ea_time(mode, reg, Size::Word));
                    Ok(())
                } else {
                    // NOT
                    self.op_unary_g4(bus, op, mode, reg)
                }
            }
            0x8 => {
                // NBCD
                if !ea_ok(mode, reg, DATA_ALT) {
                    return self.illegal(bus);
                }
                let ea = self.ea(bus, mode, reg, Size::Byte)?;
                let dst = self.read_ea(bus, ea, Size::Byte)?;
                let res = self.bcd_sub(0, dst);
                self.write_ea(bus, ea, Size::Byte, res)?;
                self.add_cycles(if mode == 0 { 6 } else { 8 + ea_time(mode, reg, Size::Byte) });
                Ok(())
            }
            0xA => {
                if op == 0x4AFC {
                    self.illegal(bus)
                } else {
                    // TAS
                    if !ea_ok(mode, reg, DATA_ALT) {
                        return self.illegal(bus);
                    }
                    let ea = self.ea(bus, mode, reg, Size::Byte)?;
                    let v = self.read_ea(bus, ea, Size::Byte)?;
                    self.logic_flags(v, Size::Byte);
                    self.write_ea(bus, ea, Size::Byte, v | 0x80)?;
                    self.add_cycles(if mode == 0 { 4 } else { 10 + ea_time(mode, reg, Size::Byte) });
                    Ok(())
                }
            }
            0xE => match op {
                0x4E73 => {
                    // RTE
                    if !self.supervisor() {
                        return self.privilege(bus);
                    }
                    let sp = self.a[7];
                    let sr = self.read16(bus, sp)?;
                    let pc = self.read32(bus, sp.wrapping_add(2))?;
                    self.a[7] = sp.wrapping_add(6);
                    self.set_sr(sr as u16);
                    self.add_cycles(20);
                    self.jump(pc)
                }
                0x4E40..=0x4E4F => {
                    let pc = self.pc;
                    self.exception(bus, vector::TRAP_BASE + (op & 15) as u8, pc, 34);
                    Ok(())
                }
                0x4E50..=0x4E57 => {
                    // LINK
                    let r = reg as usize;
                    let d = self.fetch16(bus)? as i16 as i32 as u32;
                    let sp = self.a[7].wrapping_sub(4);
                    let v = self.a[r];
                    self.write32(bus, sp, v)?;
                    self.a[7] = sp;
                    self.a[r] = sp;
                    self.a[7] = self.a[7].wrapping_add(d);
                    self.add_cycles(16);
                    Ok(())
                }
                0x4E58..=0x4E5F => {
                    // UNLK
                    let r = reg as usize;
                    self.ea_info = EA_PLUS2;
                    let sp = self.a[r];
                    let v = self.read32(bus, sp)?;
                    self.a[7] = sp.wrapping_add(4);
                    self.a[r] = v;
                    self.add_cycles(12);
                    Ok(())
                }
                0x4E60..=0x4E6F => {
                    // MOVE USP
                    if !self.supervisor() {
                        return self.privilege(bus);
                    }
                    let r = reg as usize;
                    if op & 8 != 0 {
                        self.a[r] = self.other_sp;
                    } else {
                        self.other_sp = self.a[r];
                    }
                    self.add_cycles(4);
                    Ok(())
                }
                0x4E70 => {
                    // RESET
                    if !self.supervisor() {
                        return self.privilege(bus);
                    }
                    bus.reset_instruction();
                    self.add_cycles(132);
                    Ok(())
                }
                0x4E72 => {
                    // STOP
                    if !self.supervisor() {
                        return self.privilege(bus);
                    }
                    let imm = self.fetch16(bus)? as u16;
                    self.set_sr(imm);
                    self.stopped = true;
                    self.irq_dirty = true;
                    self.add_cycles(4);
                    Ok(())
                }
                0x4E76 => {
                    // TRAPV
                    if self.flag(FLAG_V) {
                        let pc = self.pc;
                        self.exception(bus, vector::TRAPV, pc, 34);
                    } else {
                        self.add_cycles(4);
                    }
                    Ok(())
                }
                0x4E77 => {
                    // RTR
                    let sp = self.a[7];
                    let ccr = self.read16(bus, sp)?;
                    let pc = self.read32(bus, sp.wrapping_add(2))?;
                    self.a[7] = sp.wrapping_add(6);
                    self.set_ccr(ccr as u16);
                    self.add_cycles(20);
                    self.jump(pc)
                }
                _ => self.illegal(bus),
            },
            _ => self.illegal(bus),
        }
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn group4<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        match (op >> 8) & 0xF {
            0x2 => {
                if op & 0x00C0 == 0x00C0 {
                    self.illegal(bus)
                } else {
                    // CLR
                    self.op_unary_g4(bus, op, mode, reg)
                }
            }
            0x1 | 0x3 | 0x5 | 0x7 | 0x9 | 0xB | 0xD | 0xF => match op & 0x00C0 {
                0x00C0 => {
                    // LEA
                    if !ea_ok(mode, reg, CONTROL) {
                        return self.illegal(bus);
                    }
                    let addr = self.control_addr(bus, mode, reg)?;
                    self.a[((op >> 9) & 7) as usize] = addr;
                    self.add_cycles(lea_time(mode, reg));
                    Ok(())
                }
                0x0080 => self.op_chk(bus, op),
                _ => self.illegal(bus),
            },
            0x8 => {
                if op & 0x0080 != 0 {
                    if op & 0x0038 == 0 {
                        // EXT.W / EXT.L
                        let r = reg as usize;
                        if op & 0x40 == 0 {
                            let v = self.d[r] as u8 as i8 as i16 as u16 as u32;
                            self.set_d(r, Size::Word, v);
                            self.logic_flags(v, Size::Word);
                        } else {
                            let v = self.d[r] as u16 as i16 as i32 as u32;
                            self.d[r] = v;
                            self.logic_flags(v, Size::Long);
                        }
                        self.add_cycles(4);
                        Ok(())
                    } else {
                        self.op_movem(bus, op)
                    }
                } else if op & 0x00C0 == 0x0000 {
                    self.group4_cold(bus, op, mode, reg)
                } else if op & 0x0038 == 0 {
                    // SWAP
                    let r = reg as usize;
                    let v = self.d[r].rotate_left(16);
                    self.d[r] = v;
                    self.logic_flags(v, Size::Long);
                    self.add_cycles(4);
                    Ok(())
                } else {
                    // PEA
                    if !ea_ok(mode, reg, CONTROL) {
                        return self.illegal(bus);
                    }
                    let addr = self.control_addr(bus, mode, reg)?;
                    self.push32(bus, addr)?;
                    self.add_cycles(pea_time(mode, reg));
                    Ok(())
                }
            }
            0xA => {
                if op & 0x00C0 != 0x00C0 {
                    // TST
                    let size = Size::from_bits(op >> 6).unwrap();
                    if !ea_ok(mode, reg, DATA_ALT) {
                        return self.illegal(bus);
                    }
                    let v = self.read_operand(bus, mode, reg, size)?;
                    self.logic_flags(v, size);
                    self.add_cycles(4 + ea_time(mode, reg, size));
                    Ok(())
                } else {
                    self.group4_cold(bus, op, mode, reg)
                }
            }
            0xC => {
                if op & 0x0080 != 0 {
                    self.op_movem(bus, op)
                } else {
                    self.illegal(bus)
                }
            }
            0xE => {
                if op & 0x0080 != 0 {
                    // JSR (0x4E80) / JMP (0x4EC0)
                    if !ea_ok(mode, reg, CONTROL) {
                        return self.illegal(bus);
                    }
                    let addr = self.control_addr(bus, mode, reg)?;
                    let jsr = op & 0x40 == 0;
                    // Cycles before the faulting prefetch of an odd target.
                    let ae_acc = match mode_index(mode, reg) {
                        5 | 7 | 9 => 2,
                        8 => 4,
                        _ => self.acc,
                    };
                    if jsr {
                        let ret = self.pc;
                        let cost = jsr_time(mode, reg);
                        if addr & 1 != 0 {
                            self.add_cycles(cost);
                            return self.jump_timed(addr, ret, ae_acc);
                        }
                        let r = self.push32(bus, ret);
                        self.add_cycles(cost);
                        r?;
                    } else {
                        self.add_cycles(jmp_time(mode, reg));
                    }
                    let stacked = self.instr_pc.wrapping_add(2);
                    return self.jump_timed(addr, stacked, ae_acc);
                }
                match op {
                    0x4E75 => {
                        // RTS
                        let pc = self.pop32(bus)?;
                        self.add_cycles(16);
                        self.jump(pc)
                    }
                    0x4E71 => {
                        // NOP
                        self.add_cycles(4);
                        Ok(())
                    }
                    _ => self.group4_cold(bus, op, mode, reg),
                }
            }
            _ => self.group4_cold(bus, op, mode, reg),
        }
    }

    /// Address of a control addressing mode (no memory access).
    #[inline(always)]
    fn control_addr<B: Bus>(&mut self, bus: &mut B, mode: u32, reg: u32) -> R<u32> {
        match self.ea(bus, mode, reg, Size::Long)? {
            Ea::Mem(a) => Ok(a),
            _ => Ok(0),
        }
    }

    #[cold]
    fn op_chk<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        if !ea_ok(mode, reg, DATA) {
            return self.illegal(bus);
        }
        let bound = self.read_operand(bus, mode, reg, Size::Word)? as u16 as i16;
        let v = self.d[((op >> 9) & 7) as usize] as u16 as i16;
        let et = ea_time(mode, reg, Size::Word);
        // Z, V, C are "undefined"; the real chip clears V and C and sets Z
        // from the register value.
        self.set_flag(FLAG_Z, v == 0);
        self.set_flag(FLAG_V, false);
        self.set_flag(FLAG_C, false);
        // The bound comparison comes first; N reflects the sign of Dn.
        if v > bound {
            self.set_flag(FLAG_N, v < 0);
            let pc = self.pc;
            self.exception(bus, vector::CHK, pc, 38 + et);
        } else if v < 0 {
            self.set_flag(FLAG_N, true);
            let pc = self.pc;
            // Measured against SingleStepTests: 2 cycles fewer when the
            // internal 16-bit subtraction bound - Dn overflows.
            let t = if (bound as i32 - v as i32) > 32767 { 38 } else { 40 };
            self.exception(bus, vector::CHK, pc, t + et);
        } else {
            self.set_flag(FLAG_N, false);
            self.add_cycles(10 + et);
        }
        Ok(())
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn op_movem<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let to_mem = op & 0x0400 == 0;
        let size = if op & 0x40 != 0 { Size::Long } else { Size::Word };
        let class = if to_mem { CONTROL & !(M_PCD | M_PCX) | M_PRE } else { CONTROL | M_POST };
        if !ea_ok(mode, reg, class) {
            return self.illegal(bus);
        }
        // Registers still to transfer.
        let mut mask = self.fetch16(bus)?;
        let step = size_bytes(size);
        self.ea_info = EA_PLUS2;
        let per = if size.is_long() { 8 } else { 4 };
        let r = reg as usize;
        let mut n = 0u32;
        if to_mem {
            if mode == 4 {
                let mut addr = self.a[r];
                let orig = addr;
                if size.is_long() && addr >> 21 == 0xC00000 >> 21 && mask != 0 {
                    // Graphic VRAM, filled by programs in this way.
                    let count = ones(mask);
                    let low = addr.wrapping_sub(4 * count);
                    let dots = if low & WORD_CHECK == 0 { bus.low_bytes(low, 2 * count) } else { None };
                    if let Some(dots) = dots {
                        // From A7 (bit 0) down to D0 (bit 15).
                        let mut to = dots.rchunks_exact_mut(2);
                        let mut store = |v: u32| {
                            if mask & 1 != 0 {
                                if let Some(two) = to.next() {
                                    two[0] = (v >> 16) as u8;
                                    two[1] = v as u8;
                                }
                            }
                            mask >>= 1;
                        };
                        self.a.iter().rev().for_each(|&v| store(v));
                        self.d.iter().rev().for_each(|&v| store(v));
                        self.a[r] = low;
                        self.tick(8 * count);
                        self.add_cycles(8 + 8 * count);
                        return Ok(());
                    }
                }
                while mask != 0 {
                    let rn = 15 - mask.trailing_zeros() as usize;
                    mask &= mask - 1;
                    let v = if rn >= 8 {
                        if rn - 8 == r {
                            orig
                        } else {
                            self.a[(rn - 8) & 7]
                        }
                    } else {
                        self.d[rn & 7]
                    };
                    addr = addr.wrapping_sub(step);
                    if size.is_long() {
                        self.write32_low_first(bus, addr, v)?;
                    } else {
                        self.write16(bus, addr, v as u16)?;
                    }
                    n += 1;
                }
                self.a[r] = addr;
                self.add_cycles(8 + n * per);
            } else {
                let mut addr = self.control_addr(bus, mode, reg)?;
                self.ea_info |= EA_PLUS2;
                while mask != 0 {
                    let i = mask.trailing_zeros() as usize;
                    mask &= mask - 1;
                    let v = if i >= 8 { self.a[(i - 8) & 7] } else { self.d[i & 7] };
                    self.write_mem(bus, addr, size, v)?;
                    addr = addr.wrapping_add(step);
                    n += 1;
                }
                self.add_cycles(movem_base(mode, reg, true) + n * per);
            }
        } else {
            let mut addr = if mode == 3 { self.a[r] } else { self.control_addr(bus, mode, reg)? };
            self.ea_info |= EA_PLUS2;
            while mask != 0 {
                let i = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let v = size.sext(self.read_mem(bus, addr, size)?);
                if i >= 8 {
                    self.a[(i - 8) & 7] = v;
                } else {
                    self.d[i & 7] = v;
                }
                addr = addr.wrapping_add(step);
                n += 1;
            }
            // The 68000 performs one extra word read past the last register.
            self.read16(bus, addr)?;
            if mode == 3 {
                self.a[r] = addr;
            }
            self.add_cycles(movem_base(mode, reg, false) + n * per);
        }
        Ok(())
    }

    // =================================================================
    // Group 5: ADDQ/SUBQ/Scc/DBcc
    // =================================================================

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn group5<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let cc = (op >> 8) & 15;
        if (op >> 6) & 3 == 3 {
            if mode == 1 {
                // DBcc
                let base = self.pc;
                let disp = self.fetch16(bus)? as i16 as i32 as u32;
                if self.cond(cc) {
                    self.add_cycles(12);
                    return Ok(());
                }
                let r = reg as usize;
                let cnt = (self.d[r] as u16).wrapping_sub(1);
                if cnt == 0xFFFF {
                    self.set_d(r, Size::Word, cnt as u32);
                    self.add_cycles(14);
                    return Ok(());
                }
                self.add_cycles(10);
                let stacked = self.pc;
                let target = base.wrapping_add(disp);
                self.jump_timed(target, stacked, 2)?;
                self.set_d(r, Size::Word, cnt as u32);
                return Ok(());
            }
            // Scc
            if !ea_ok(mode, reg, DATA_ALT) {
                return self.illegal(bus);
            }
            let t = self.cond(cc);
            let v = if t { 0xFF } else { 0 };
            if mode == 0 {
                self.set_d(reg as usize, Size::Byte, v);
                self.add_cycles(if t { 6 } else { 4 });
                return Ok(());
            }
            let ea = self.ea(bus, mode, reg, Size::Byte)?;
            self.read_ea(bus, ea, Size::Byte)?;
            self.write_ea(bus, ea, Size::Byte, v)?;
            self.add_cycles(8 + ea_time(mode, reg, Size::Byte));
            return Ok(());
        }
        match (op >> 6) & 3 {
            0 => self.addq_sized(bus, op, Size::Byte),
            1 => self.addq_sized(bus, op, Size::Word),
            _ => self.addq_sized(bus, op, Size::Long),
        }
    }

    /// ADDQ / SUBQ
    #[inline(always)]
    fn addq_sized<B: Bus>(&mut self, bus: &mut B, op: u32, size: Size) -> R<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        if !ea_ok(mode, reg, ALTERABLE) || (mode == 1 && size == Size::Byte) {
            return self.illegal(bus);
        }
        let mut data = ((op >> 9) & 7) as u32;
        if data == 0 {
            data = 8;
        }
        let sub = op & 0x0100 != 0;
        if mode == 1 {
            let r = reg as usize;
            self.a[r] = if sub { self.a[r].wrapping_sub(data) } else { self.a[r].wrapping_add(data) };
            self.add_cycles(8);
            return Ok(());
        }
        let r = reg as usize;
        let addr = if mode == 0 {
            0
        } else if mode == 2 {
            self.note_ea(mode, reg, size);
            self.a[r]
        } else {
            self.ea_mem(bus, (mode << 3) | reg, size)?
        };
        let dst = if mode == 0 { self.d[r] } else { self.read_mem(bus, addr, size)? };
        let res = if sub {
            self.sub_core(data, dst, 0, size, SubMode::Sub)
        } else {
            self.add_core(data, dst, 0, size, false)
        };
        if mode == 0 {
            self.set_d(r, size, res);
            self.add_cycles(if size.is_long() { 8 } else { 4 });
        } else {
            self.write_mem(bus, addr, size, res)?;
            self.add_cycles(if size.is_long() { 12 } else { 8 } + ea_time(mode, reg, size));
        }
        Ok(())
    }

    // =================================================================
    // Group 6: Bcc/BRA/BSR
    // =================================================================

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn op_bcc<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let cc = (op >> 8) & 15;
        let base = self.pc;
        let d8 = op & 0xFF;
        let (disp, word) = if d8 == 0 {
            (self.fetch16(bus)? as i16 as i32 as u32, true)
        } else {
            (d8 as u8 as i8 as i32 as u32, false)
        };
        let target = base.wrapping_add(disp);
        let stacked = base;
        match cc {
            0 => {
                self.note_loop(d8, target);
                self.add_cycles(10);
                self.jump_timed(target, stacked, 2)
            }
            1 => {
                // BSR
                let ret = self.pc;
                let r = self.push32(bus, ret);
                self.add_cycles(18);
                r?;
                self.jump_timed(target, target, 10)
            }
            _ => {
                if self.cond(cc) {
                    self.note_loop(d8, target);
                    self.add_cycles(10);
                    self.jump_timed(target, stacked, 2)
                } else {
                    self.add_cycles(if word { 12 } else { 8 });
                    Ok(())
                }
            }
        }
    }

    // =================================================================
    // Group 8: OR/DIVU/DIVS/SBCD
    // =================================================================

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn group8<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let opmode = (op >> 6) & 7;
        match opmode {
            3 => self.op_divu(bus, op),
            7 => self.op_divs(bus, op),
            _ => {
                if op & 0x01F0 == 0x0100 {
                    self.op_bcd(bus, op, false)
                } else {
                    self.op_logic_arith(bus, op, Alu::Or)
                }
            }
        }
    }

    /// OR/AND/ADD/SUB <ea>,Dn (opmode 0..=2).
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn op_alu_dn<const KIND: u32, B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let kind = const {
            match KIND {
                ALU_OR => Alu::Or,
                ALU_AND => Alu::And,
                ALU_SUB => Alu::Sub,
                _ => Alu::Add,
            }
        };
        match (op >> 6) & 3 {
            0 => self.alu_dn_sized(bus, op, kind, Size::Byte),
            1 => self.alu_dn_sized(bus, op, kind, Size::Word),
            _ => self.alu_dn_sized(bus, op, kind, Size::Long),
        }
    }

    #[inline(always)]
    fn alu_dn_sized<B: Bus>(&mut self, bus: &mut B, op: u32, kind: Alu, size: Size) -> R<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        let dr = ((op >> 9) & 7) as usize;
        let time = ALU_DN[(if size.is_long() { 64 } else { 0 } | (op & 63)) as usize] as u32;
        if time == 0 || (mode == 1 && (size == Size::Byte || matches!(kind, Alu::Or | Alu::And))) {
            return self.illegal(bus);
        }
        let src = self.read_operand(bus, mode, reg, size)?;
        let dst = self.d[dr];
        let res = self.alu(kind, src, dst, size);
        self.set_d(dr, size, res);
        self.add_cycles(time);
        Ok(())
    }

    /// CMP <ea>,Dn.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn op_cmp<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        match (op >> 6) & 3 {
            0 => self.cmp_sized(bus, op, Size::Byte),
            1 => self.cmp_sized(bus, op, Size::Word),
            _ => self.cmp_sized(bus, op, Size::Long),
        }
    }

    #[inline(always)]
    fn cmp_sized<B: Bus>(&mut self, bus: &mut B, op: u32, size: Size) -> R<()> {
        let (mode, reg) = ((op >> 3) & 7, op & 7);
        if !ea_ok(mode, reg, if size == Size::Byte { DATA } else { ALL }) {
            return self.illegal(bus);
        }
        let src = self.read_operand(bus, mode, reg, size)?;
        self.sub_core(src, self.d[((op >> 9) & 7) as usize], 0, size, SubMode::Cmp);
        self.add_cycles(if size.is_long() { 6 } else { 4 } + ea_time(mode, reg, size));
        Ok(())
    }

    /// OR/AND/ADD/SUB Dn,<ea> (opmode 4..=6).
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn op_logic_arith<B: Bus>(&mut self, bus: &mut B, op: u32, kind: Alu) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let dr = ((op >> 9) & 7) as usize;
        let opmode = (op >> 6) & 7;
        let size = Size::from_bits(opmode).unwrap_or(Size::Long);
        if !ea_ok(mode, reg, MEM_ALT) {
            return self.illegal(bus);
        }
        let Ea::Mem(addr) = self.ea(bus, mode, reg, size)? else {
            return Ok(()); // cannot happen: MEM_ALT
        };
        let dst = self.read_mem(bus, addr, size)?;
        let src = self.d[dr] & size.mask();
        let res = self.alu(kind, src, dst, size);
        self.write_mem(bus, addr, size, res)?;
        let et = ea_time(mode, reg, size);
        self.add_cycles(if size.is_long() { 12 + et } else { 8 + et });
        Ok(())
    }

    fn op_divu<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        if !ea_ok(mode, reg, DATA) {
            return self.illegal(bus);
        }
        let src = self.read_operand(bus, mode, reg, Size::Word)?;
        let et = ea_time(mode, reg, Size::Word);
        let dr = ((op >> 9) & 7) as usize;
        let dividend = self.d[dr];
        if src == 0 {
            self.divide_by_zero(bus, et);
            return Ok(());
        }
        let q = dividend / src;
        if q > 0xFFFF {
            self.sr = (self.sr & 0xFF00) | (self.sr & FLAG_X) | FLAG_V | FLAG_N;
            self.add_cycles(10 + et);
            return Ok(());
        }
        let r = dividend % src;
        self.d[dr] = (r << 16) | q;
        self.logic_flags(q, Size::Word);
        self.add_cycles(divu_cycles(dividend, src as u16) + et);
        Ok(())
    }

    fn op_divs<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        if !ea_ok(mode, reg, DATA) {
            return self.illegal(bus);
        }
        let src = self.read_operand(bus, mode, reg, Size::Word)? as u16 as i16 as i32;
        let et = ea_time(mode, reg, Size::Word);
        let dr = ((op >> 9) & 7) as usize;
        let dividend = self.d[dr] as i32;
        if src == 0 {
            self.divide_by_zero(bus, et);
            return Ok(());
        }
        let cyc = divs_cycles(dividend, src as i16);
        if dividend == i32::MIN && src == -1 {
            self.sr = (self.sr & 0xFF00) | (self.sr & FLAG_X) | FLAG_V | FLAG_N;
            self.add_cycles(cyc + et);
            return Ok(());
        }
        let q = dividend / src;
        if !(-32768..=32767).contains(&q) {
            self.sr = (self.sr & 0xFF00) | (self.sr & FLAG_X) | FLAG_V | FLAG_N;
            self.add_cycles(cyc + et);
            return Ok(());
        }
        let r = dividend % src;
        self.d[dr] = ((r as u32) << 16) | (q as u32 & 0xFFFF);
        self.logic_flags(q as u32, Size::Word);
        self.add_cycles(cyc + et);
        Ok(())
    }

    #[cold]
    fn divide_by_zero<B: Bus>(&mut self, bus: &mut B, et: u32) {
        // N, Z, V are undefined; C is always cleared.
        self.sr &= !(FLAG_C | FLAG_V | FLAG_N | FLAG_Z);
        let pc = self.pc;
        self.exception(bus, vector::ZERO_DIVIDE, pc, 38 + et);
    }

    /// ABCD (add = true) / SBCD.
    fn op_bcd<B: Bus>(&mut self, bus: &mut B, op: u32, add: bool) -> R<()> {
        let rx = ((op >> 9) & 7) as usize;
        let ry = (op & 7) as usize;
        if op & 8 == 0 {
            let src = self.d[ry] & 0xFF;
            let dst = self.d[rx] & 0xFF;
            let res = if add { self.bcd_add(src, dst) } else { self.bcd_sub(dst, src) };
            self.set_d(rx, Size::Byte, res);
            self.add_cycles(6);
        } else {
            let sa = self.a[ry].wrapping_sub(if ry == 7 { 2 } else { 1 });
            self.a[ry] = sa;
            let src = self.read8(bus, sa)? as u32;
            let da = self.a[rx].wrapping_sub(if rx == 7 { 2 } else { 1 });
            self.a[rx] = da;
            let dst = self.read8(bus, da)? as u32;
            let res = if add { self.bcd_add(src, dst) } else { self.bcd_sub(dst, src) };
            self.write8(bus, da, res as u8)?;
            self.add_cycles(18);
        }
        Ok(())
    }

    fn bcd_add(&mut self, src: u32, dst: u32) -> u32 {
        let x = (self.sr & FLAG_X != 0) as u32;
        let bin = dst + src + x;
        let mut res = bin;
        if (dst & 0x0F) + (src & 0x0F) + x > 9 {
            res += 6;
        }
        let carry = res > 0x9F || bin > 0x99;
        if carry {
            res += 0x60;
        }
        let res8 = res & 0xFF;
        let mut ccr = self.sr & FLAG_Z;
        if carry {
            ccr |= FLAG_C | FLAG_X;
        }
        if res8 != 0 {
            ccr &= !FLAG_Z;
        }
        if res8 & 0x80 != 0 {
            ccr |= FLAG_N;
        }
        if !bin & res8 & 0x80 != 0 {
            ccr |= FLAG_V;
        }
        self.sr = (self.sr & 0xFF00) | ccr;
        res8
    }

    fn bcd_sub(&mut self, dst: u32, src: u32) -> u32 {
        let x = (self.sr & FLAG_X != 0) as u32;
        let bin = dst.wrapping_sub(src).wrapping_sub(x);
        let mut res = bin;
        let mut carry = false;
        if (dst & 0x0F) < (src & 0x0F) + x {
            // Low nibble borrow: decimal correction; a borrow out of the
            // corrected value also sets the carry.
            res = res.wrapping_sub(6);
            if (bin & 0x1FF) < 6 && dst >= src + x {
                carry = true;
            }
        }
        if dst < src + x {
            res = res.wrapping_sub(0x60);
            carry = true;
        }
        let res8 = res & 0xFF;
        let mut ccr = self.sr & FLAG_Z;
        if carry {
            ccr |= FLAG_C | FLAG_X;
        }
        if res8 != 0 {
            ccr &= !FLAG_Z;
        }
        if res8 & 0x80 != 0 {
            ccr |= FLAG_N;
        }
        if bin & !res8 & 0x80 != 0 {
            ccr |= FLAG_V;
        }
        self.sr = (self.sr & 0xFF00) | ccr;
        res8
    }

    // =================================================================
    // Group 9 / D: SUB/SUBA/SUBX, ADD/ADDA/ADDX
    // =================================================================

    /// ADDX.L Dy,Dx on its own: programs that step along lines do little else.
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn addx_long(&mut self, op: u32) {
        let src = self.d[(op & 7) as usize];
        let rx = ((op >> 9) & 7) as usize;
        let dst = self.d[rx];
        let sr = self.sr as u32;
        let res = dst.wrapping_add(src).wrapping_add((sr >> 4) & 1);
        self.d[rx] = res;
        let carry = ((src & dst) | (!res & (src | dst))) >> 31;
        let v = ((src ^ res) & (dst ^ res)) >> 30 & FLAG_V as u32;
        // Z stays as it is or goes away.
        let keep = if res == 0 { 0xFF00 | FLAG_Z as u32 } else { 0xFF00 };
        self.sr = (sr & keep | carry * (FLAG_C | FLAG_X) as u32 | v | (res >> 28) & FLAG_N as u32) as u16;
        self.add_cycles(8);
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn group9d<B: Bus>(&mut self, bus: &mut B, op: u32, kind: Alu) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let opmode = (op >> 6) & 7;
        if opmode == 3 || opmode == 7 {
            // ADDA / SUBA
            let size = if opmode == 7 { Size::Long } else { Size::Word };
            if !ea_ok(mode, reg, ALL) {
                return self.illegal(bus);
            }
            let src = size.sext(self.read_operand(bus, mode, reg, size)?);
            let r = ((op >> 9) & 7) as usize;
            self.a[r] = if kind == Alu::Add { self.a[r].wrapping_add(src) } else { self.a[r].wrapping_sub(src) };
            let et = ea_time(mode, reg, size);
            self.add_cycles(if size.is_long() {
                if mode == 0 || mode == 1 || (mode == 7 && reg == 4) {
                    8 + et
                } else {
                    6 + et
                }
            } else {
                8 + et
            });
            return Ok(());
        }
        if op & 0x0130 == 0x0100 {
            // ADDX / SUBX
            let size = Size::from_bits(opmode).unwrap_or(Size::Long);
            let rx = ((op >> 9) & 7) as usize;
            let ry = reg as usize;
            let x = (self.sr & FLAG_X != 0) as u32;
            if op & 8 == 0 {
                let src = self.d[ry] & size.mask();
                let dst = self.d[rx] & size.mask();
                let res = if kind == Alu::Add {
                    self.add_core(src, dst, x, size, true)
                } else {
                    self.sub_core(src, dst, x, size, SubMode::Subx)
                };
                self.set_d(rx, size, res);
                self.add_cycles(if size.is_long() { 8 } else { 4 });
            } else {
                self.ea_info = EA_PLUS2;
                self.tick(2);
                let step = |r: usize| if size == Size::Byte && r == 7 { 2 } else { size_bytes(size) };
                let (src, dst, da);
                if size.is_long() {
                    // Long: each operand is read low word first (at An-2),
                    // and the registers only change once both reads are done.
                    let sa = self.a[ry].wrapping_sub(4);
                    let slo = self.read16(bus, sa.wrapping_add(2))? as u32;
                    self.a[ry] = sa.wrapping_add(2);
                    let shi = self.read16(bus, sa)? as u32;
                    self.a[ry] = sa;
                    src = (shi << 16) | slo;
                    let dd = self.a[rx].wrapping_sub(4);
                    let dlo = self.read16(bus, dd.wrapping_add(2))? as u32;
                    self.a[rx] = dd.wrapping_add(2);
                    let dhi = self.read16(bus, dd)? as u32;
                    self.a[rx] = dd;
                    dst = (dhi << 16) | dlo;
                    da = dd;
                } else {
                    let sa = self.a[ry].wrapping_sub(step(ry));
                    self.a[ry] = sa;
                    src = self.read_mem(bus, sa, size)?;
                    da = self.a[rx].wrapping_sub(step(rx));
                    self.a[rx] = da;
                    dst = self.read_mem(bus, da, size)?;
                }
                let res = if kind == Alu::Add {
                    self.add_core(src, dst, x, size, true)
                } else {
                    self.sub_core(src, dst, x, size, SubMode::Subx)
                };
                if size.is_long() {
                    self.write16(bus, da.wrapping_add(2), res as u16)?;
                    self.write16(bus, da, (res >> 16) as u16)?;
                } else {
                    self.write_mem(bus, da, size, res)?;
                }
                self.add_cycles(if size.is_long() { 30 } else { 18 });
            }
            return Ok(());
        }
        self.op_logic_arith(bus, op, kind)
    }

    // =================================================================
    // Group B: CMP/CMPA/CMPM/EOR
    // =================================================================

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn group_b<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let opmode = (op >> 6) & 7;
        let r = ((op >> 9) & 7) as usize;
        match opmode {
            3 | 7 => {
                // CMPA
                let size = if opmode == 7 { Size::Long } else { Size::Word };
                if !ea_ok(mode, reg, ALL) {
                    return self.illegal(bus);
                }
                let src = size.sext(self.read_operand(bus, mode, reg, size)?);
                self.sub_core(src, self.a[r], 0, Size::Long, SubMode::Cmp);
                self.add_cycles(6 + ea_time(mode, reg, size));
                Ok(())
            }
            _ => {
                let size = Size::from_bits(opmode).unwrap_or(Size::Long);
                if mode == 1 {
                    // CMPM (Ay)+,(Ax)+
                    let ry = reg as usize;
                    self.ea_info = EA_PLUS2;
                    // The address registers are bumped by 2 before each read
                    // (as seen when the read faults), then by the rest.
                    let step = |r: usize| if size == Size::Byte && r == 7 { 2 } else { size_bytes(size) };
                    let sa = self.a[ry];
                    if size != Size::Byte {
                        self.a[ry] = sa.wrapping_add(2);
                    }
                    let src = self.read_mem(bus, sa, size)?;
                    self.a[ry] = sa.wrapping_add(step(ry));
                    let da = self.a[r];
                    let dst = self.read_mem(bus, da, size)?;
                    self.a[r] = da.wrapping_add(step(r));
                    self.sub_core(src, dst, 0, size, SubMode::Cmp);
                    self.add_cycles(if size.is_long() { 20 } else { 12 });
                    return Ok(());
                }
                // EOR Dn,<ea>
                if !ea_ok(mode, reg, DATA_ALT) {
                    return self.illegal(bus);
                }
                let ea = self.ea(bus, mode, reg, size)?;
                let dst = self.read_ea(bus, ea, size)?;
                let res = self.alu(Alu::Eor, self.d[r], dst, size);
                self.write_ea(bus, ea, size, res)?;
                let et = ea_time(mode, reg, size);
                self.add_cycles(if mode == 0 {
                    if size.is_long() {
                        8
                    } else {
                        4
                    }
                } else if size.is_long() {
                    12 + et
                } else {
                    8 + et
                });
                Ok(())
            }
        }
    }

    // =================================================================
    // Group C: AND/MULU/MULS/ABCD/EXG
    // =================================================================

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn group_c<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let mode = (op >> 3) & 7;
        let reg = op & 7;
        let opmode = (op >> 6) & 7;
        let r = ((op >> 9) & 7) as usize;
        match opmode {
            3 => {
                // MULU
                if !ea_ok(mode, reg, DATA) {
                    return self.illegal(bus);
                }
                let src = self.read_operand(bus, mode, reg, Size::Word)? & 0xFFFF;
                let res = (self.d[r] & 0xFFFF) * src;
                self.d[r] = res;
                self.logic_flags(res, Size::Long);
                self.add_cycles(38 + 2 * src.count_ones() + ea_time(mode, reg, Size::Word));
                Ok(())
            }
            7 => {
                // MULS
                if !ea_ok(mode, reg, DATA) {
                    return self.illegal(bus);
                }
                let src = self.read_operand(bus, mode, reg, Size::Word)? & 0xFFFF;
                let res = ((self.d[r] as u16 as i16 as i32) * (src as u16 as i16 as i32)) as u32;
                self.d[r] = res;
                self.logic_flags(res, Size::Long);
                let x = src << 1;
                let n = ((x ^ (x >> 1)) & 0xFFFF).count_ones();
                self.add_cycles(38 + 2 * n + ea_time(mode, reg, Size::Word));
                Ok(())
            }
            _ => {
                if op & 0x01F0 == 0x0100 {
                    return self.op_bcd(bus, op, true);
                }
                match op & 0x01F8 {
                    0x0140 => {
                        self.d.swap(r, reg as usize);
                        self.add_cycles(6);
                        return Ok(());
                    }
                    0x0148 => {
                        self.a.swap(r, reg as usize);
                        self.add_cycles(6);
                        return Ok(());
                    }
                    0x0188 => {
                        core::mem::swap(&mut self.d[r], &mut self.a[reg as usize]);
                        self.add_cycles(6);
                        return Ok(());
                    }
                    _ => {}
                }
                if opmode >= 4 && mode < 2 {
                    return self.illegal(bus);
                }
                self.op_logic_arith(bus, op, Alu::And)
            }
        }
    }

    // =================================================================
    // Group E: shifts and rotates
    // =================================================================

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn group_e<B: Bus>(&mut self, bus: &mut B, op: u32) -> R<()> {
        let left = op & 0x0100 != 0;
        if (op >> 6) & 3 == 3 {
            // Memory shift by one.
            let mode = (op >> 3) & 7;
            let reg = op & 7;
            if op & 0x0800 != 0 || !ea_ok(mode, reg, MEM_ALT) {
                return self.illegal(bus);
            }
            let kind = (op >> 9) & 3;
            let ea = self.ea(bus, mode, reg, Size::Word)?;
            let v = self.read_ea(bus, ea, Size::Word)?;
            let res = self.shift(kind, left, v, 1, Size::Word);
            self.write_ea(bus, ea, Size::Word, res)?;
            self.add_cycles(8 + ea_time(mode, reg, Size::Word));
            return Ok(());
        }
        let size = Size::from_bits(op >> 6).unwrap_or(Size::Long);
        let r = (op & 7) as usize;
        let cr = ((op >> 9) & 7) as usize;
        let count = if op & 0x20 != 0 {
            self.d[cr] & 63
        } else if cr == 0 {
            8
        } else {
            cr as u32
        };
        let kind = (op >> 3) & 3;
        let v = self.d[r] & size.mask();
        let res = self.shift(kind, left, v, count, size);
        self.set_d(r, size, res);
        self.add_cycles(if size.is_long() { 8 } else { 6 } + 2 * count);
        Ok(())
    }

    /// kind: 0 = AS, 1 = LS, 2 = ROX, 3 = RO.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn shift(&mut self, kind: u32, left: bool, v: u32, count: u32, size: Size) -> u32 {
        let bits = size.bits();
        let msb = size.msb();
        let mask = size.mask();
        let mut v = v & mask;
        let mut x = self.sr & FLAG_X != 0;
        let mut c = false;
        let mut ovf = false;
        match kind {
            0 => {
                if count > 0 {
                    if left {
                        if count >= bits {
                            c = count == bits && (v & 1) != 0;
                            ovf = v != 0;
                            v = 0;
                        } else {
                            c = ((v >> (bits - count)) & 1) != 0;
                            let sv = size.sext(v) as i32;
                            let shifted = (v << count) & mask;
                            ovf = ((size.sext(shifted) as i32) >> count) != sv;
                            v = shifted;
                        }
                    } else {
                        let sv = size.sext(v) as i32;
                        if count >= bits {
                            c = sv < 0;
                            v = if sv < 0 { mask } else { 0 };
                        } else {
                            c = ((v >> (count - 1)) & 1) != 0;
                            v = ((sv >> count) as u32) & mask;
                        }
                    }
                    x = c;
                }
            }
            1 => {
                if count > 0 {
                    if left {
                        if count >= bits {
                            c = count == bits && (v & 1) != 0;
                            v = 0;
                        } else {
                            c = ((v >> (bits - count)) & 1) != 0;
                            v = (v << count) & mask;
                        }
                    } else if count >= bits {
                        c = count == bits && (v & msb) != 0;
                        v = 0;
                    } else {
                        c = ((v >> (count - 1)) & 1) != 0;
                        v >>= count;
                    }
                    x = c;
                }
            }
            2 => {
                let r = count % (bits + 1);
                if r > 0 {
                    let width = bits + 1;
                    let wmask = (1u64 << width) - 1;
                    let w = (v as u64) | ((x as u64) << bits);
                    let rw = if left {
                        ((w << r) | (w >> (width - r))) & wmask
                    } else {
                        ((w >> r) | (w << (width - r))) & wmask
                    };
                    v = (rw as u32) & mask;
                    x = ((rw >> bits) & 1) != 0;
                }
                c = x;
            }
            _ => {
                if count > 0 {
                    let r = count & (bits - 1);
                    if left {
                        if r != 0 {
                            v = ((v << r) | (v >> (bits - r))) & mask;
                        }
                        c = (v & 1) != 0;
                    } else {
                        if r != 0 {
                            v = ((v >> r) | (v << (bits - r))) & mask;
                        }
                        c = (v & msb) != 0;
                    }
                }
            }
        }
        let mut ccr = 0;
        if x {
            ccr |= FLAG_X;
        }
        if c {
            ccr |= FLAG_C;
        }
        if ovf {
            ccr |= FLAG_V;
        }
        if v & msb != 0 {
            ccr |= FLAG_N;
        }
        if v == 0 {
            ccr |= FLAG_Z;
        }
        self.sr = (self.sr & 0xFF00) | ccr;
        v
    }
}

#[derive(Clone, Copy)]
enum SubMode {
    Sub,
    Cmp,
    Subx,
}

/// Marks an invalid operand in the tables below (more than any time).
const MOVE_BAD: u32 = 0x60;

hot_table! {
    /// OR/AND/ADD/SUB <ea>,Dn: time by source field, for byte and word, then
    /// for long; 0 for an invalid operand.
    ALU_DN: [u8; 128] = i => {
        let (mode, reg) = ((i >> 3) & 7, i & 7);
        let idx = mode_index(mode, reg);
        if idx == 12 {
            0
        } else if i < 64 {
            4 + ea_time_calc(mode, reg, Size::Word) as u8
        } else if idx < 2 || idx == 11 {
            8 + ea_time_calc(mode, reg, Size::Long) as u8
        } else {
            6 + ea_time_calc(mode, reg, Size::Long) as u8
        }
    }
}
hot_table! {
    /// MOVE: base time and source time, by size and source field.
    MOVE_SRC: [u8; 192] = i => {
        let (mode, reg) = ((i >> 3) & 7, i & 7);
        if mode_index(mode, reg) == 12 || (i < 64 && mode == 1) {
            MOVE_BAD as u8
        } else {
            4 + ea_time_calc(mode, reg, if i < 128 { Size::Word } else { Size::Long }) as u8
        }
    }
}
hot_table! {
    /// MOVE: destination time, by size and destination field (register
    /// first, then mode).
    MOVE_DST: [u8; 192] = i => {
        let (mode, reg) = (i & 7, (i >> 3) & 7);
        if (mode == 7 && reg > 1) || (i < 64 && mode == 1) {
            MOVE_BAD as u8
        } else {
            move_dest_time(mode, reg, if i < 128 { Size::Word } else { Size::Long }) as u8
        }
    }
}

/// Destination cost of MOVE (beyond source EA and the base 4 cycles).
/// Packed as 4-bit nibbles storing `cycles / 2` for mode index 0..=12.
const fn move_dest_time(mode: u32, reg: u32, size: Size) -> u32 {
    const MOVE_DEST_BW: u64 = 0x0_0006_4542_2200;
    const MOVE_DEST_L: u64 = 0x0_0008_6764_4400;
    let tbl = if size.is_long() { MOVE_DEST_L } else { MOVE_DEST_BW };
    let idx = mode_index(mode, reg);
    (((tbl >> (idx * 4)) & 0xF) as u32) << 1
}

const fn jmp_time(mode: u32, reg: u32) -> u32 {
    match mode_index(mode, reg) {
        2 => 8,
        5 => 10,
        6 => 14,
        7 => 10,
        8 => 12,
        9 => 10,
        10 => 14,
        _ => 8,
    }
}

const fn jsr_time(mode: u32, reg: u32) -> u32 {
    match mode_index(mode, reg) {
        2 => 16,
        5 => 18,
        6 => 22,
        7 => 18,
        8 => 20,
        9 => 18,
        10 => 22,
        _ => 16,
    }
}

const fn lea_time(mode: u32, reg: u32) -> u32 {
    match mode_index(mode, reg) {
        2 => 4,
        5 => 8,
        6 => 12,
        7 => 8,
        8 => 12,
        9 => 8,
        10 => 12,
        _ => 4,
    }
}

const fn pea_time(mode: u32, reg: u32) -> u32 {
    match mode_index(mode, reg) {
        2 => 12,
        5 => 16,
        6 => 20,
        7 => 16,
        8 => 20,
        9 => 16,
        10 => 20,
        _ => 12,
    }
}

const fn movem_base(mode: u32, reg: u32, to_mem: bool) -> u32 {
    let i = mode_index(mode, reg);
    if to_mem {
        match i {
            2 | 4 => 8,
            5 => 12,
            6 => 14,
            7 => 12,
            8 => 16,
            _ => 8,
        }
    } else {
        match i {
            2 | 3 => 12,
            5 => 16,
            6 => 18,
            7 => 16,
            8 => 20,
            9 => 16,
            10 => 18,
            _ => 12,
        }
    }
}

/// DIVU execution time (without EA), after Jorge Cwik's analysis.
fn divu_cycles(dividend: u32, divisor: u16) -> u32 {
    let divisor = divisor as u32;
    if (dividend >> 16) >= divisor {
        return 10;
    }
    let mut mcycles = 38u32;
    let hdivisor = divisor << 16;
    let mut dividend = dividend;
    for _ in 0..15 {
        let temp = dividend;
        dividend <<= 1;
        if (temp as i32) < 0 {
            dividend = dividend.wrapping_sub(hdivisor);
        } else {
            mcycles += 2;
            if dividend >= hdivisor {
                dividend -= hdivisor;
                mcycles -= 1;
            }
        }
    }
    mcycles * 2
}

/// DIVS execution time (without EA), after Jorge Cwik's analysis.
fn divs_cycles(dividend: i32, divisor: i16) -> u32 {
    let mut mcycles = 6u32;
    if dividend < 0 {
        mcycles += 1;
    }
    let adividend = dividend.unsigned_abs();
    let adivisor = (divisor as i32).unsigned_abs();
    if (adividend >> 16) >= adivisor {
        return (mcycles + 2) * 2;
    }
    let mut aquot = adividend / adivisor;
    mcycles += 55;
    if divisor >= 0 {
        if dividend >= 0 {
            mcycles -= 1;
        } else {
            mcycles += 1;
        }
    }
    for _ in 0..15 {
        if (aquot as i16) >= 0 {
            mcycles += 1;
        }
        aquot <<= 1;
    }
    mcycles * 2
}

// Silence an unused-import warning when SR_S is not referenced.
const _: u16 = SR_S;

#[cfg(test)]
mod tests {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum G4Kind {
        Illegal,
        Reset,
        Nop,
        Stop,
        Rte,
        Rts,
        Trapv,
        Rtr,
        Trap,
        Link,
        Unlk,
        MoveUsp,
        JsrJmp,
        Lea,
        Chk,
        MoveFromSr,
        MoveToCcr,
        MoveToSr,
        Nbcd,
        Swap,
        Pea,
        Ext,
        Movem,
        Tas,
        Unary,
        Tst,
    }

    fn classify_old(op: u16) -> G4Kind {
        match op {
            0x4AFC => return G4Kind::Illegal,
            0x4E70 => return G4Kind::Reset,
            0x4E71 => return G4Kind::Nop,
            0x4E72 => return G4Kind::Stop,
            0x4E73 => return G4Kind::Rte,
            0x4E75 => return G4Kind::Rts,
            0x4E76 => return G4Kind::Trapv,
            0x4E77 => return G4Kind::Rtr,
            _ => {}
        }
        if op & 0xFFF0 == 0x4E40 {
            return G4Kind::Trap;
        }
        if op & 0xFFF8 == 0x4E50 {
            return G4Kind::Link;
        }
        if op & 0xFFF8 == 0x4E58 {
            return G4Kind::Unlk;
        }
        if op & 0xFFF0 == 0x4E60 {
            return G4Kind::MoveUsp;
        }
        if op & 0xFF80 == 0x4E80 {
            return G4Kind::JsrJmp;
        }
        if op & 0xF1C0 == 0x41C0 {
            return G4Kind::Lea;
        }
        if op & 0xF1C0 == 0x4180 {
            return G4Kind::Chk;
        }
        if op & 0xFFC0 == 0x40C0 {
            return G4Kind::MoveFromSr;
        }
        if op & 0xFFC0 == 0x44C0 {
            return G4Kind::MoveToCcr;
        }
        if op & 0xFFC0 == 0x46C0 {
            return G4Kind::MoveToSr;
        }
        if op & 0xFFC0 == 0x4800 {
            return G4Kind::Nbcd;
        }
        if op & 0xFFF8 == 0x4840 {
            return G4Kind::Swap;
        }
        if op & 0xFFC0 == 0x4840 {
            return G4Kind::Pea;
        }
        if op & 0xFFB8 == 0x4880 {
            return G4Kind::Ext;
        }
        if op & 0xFB80 == 0x4880 {
            return G4Kind::Movem;
        }
        if op & 0xFFC0 == 0x4AC0 {
            return G4Kind::Tas;
        }
        if (op >> 6) & 3 == 3 {
            return G4Kind::Illegal;
        }
        match op & 0xFF00 {
            0x4000 | 0x4200 | 0x4400 | 0x4600 => G4Kind::Unary,
            0x4A00 => G4Kind::Tst,
            _ => G4Kind::Illegal,
        }
    }

    fn classify_new(op: u16) -> G4Kind {
        match (op >> 8) & 0xF {
            0x0 => {
                if op & 0x00C0 == 0x00C0 { G4Kind::MoveFromSr } else { G4Kind::Unary }
            }
            0x2 => {
                if op & 0x00C0 == 0x00C0 { G4Kind::Illegal } else { G4Kind::Unary }
            }
            0x4 => {
                if op & 0x00C0 == 0x00C0 { G4Kind::MoveToCcr } else { G4Kind::Unary }
            }
            0x6 => {
                if op & 0x00C0 == 0x00C0 { G4Kind::MoveToSr } else { G4Kind::Unary }
            }
            0x1 | 0x3 | 0x5 | 0x7 | 0x9 | 0xB | 0xD | 0xF => match op & 0x00C0 {
                0x00C0 => G4Kind::Lea,
                0x0080 => G4Kind::Chk,
                _ => G4Kind::Illegal,
            },
            0x8 => {
                if op & 0x0080 != 0 {
                    if op & 0x0038 == 0 { G4Kind::Ext } else { G4Kind::Movem }
                } else if op & 0x00C0 == 0x0000 {
                    G4Kind::Nbcd
                } else if op & 0x0038 == 0 {
                    G4Kind::Swap
                } else {
                    G4Kind::Pea
                }
            }
            0xA => {
                if op & 0x00C0 != 0x00C0 {
                    G4Kind::Tst
                } else if op == 0x4AFC {
                    G4Kind::Illegal
                } else {
                    G4Kind::Tas
                }
            }
            0xC => {
                if op & 0x0080 != 0 { G4Kind::Movem } else { G4Kind::Illegal }
            }
            0xE => {
                if op & 0x0080 != 0 {
                    return G4Kind::JsrJmp;
                }
                match op {
                    0x4E75 => G4Kind::Rts,
                    0x4E73 => G4Kind::Rte,
                    0x4E71 => G4Kind::Nop,
                    0x4E40..=0x4E4F => G4Kind::Trap,
                    0x4E50..=0x4E57 => G4Kind::Link,
                    0x4E58..=0x4E5F => G4Kind::Unlk,
                    0x4E60..=0x4E6F => G4Kind::MoveUsp,
                    0x4E70 => G4Kind::Reset,
                    0x4E72 => G4Kind::Stop,
                    0x4E76 => G4Kind::Trapv,
                    0x4E77 => G4Kind::Rtr,
                    _ => G4Kind::Illegal,
                }
            }
            _ => G4Kind::Illegal,
        }
    }

    #[test]
    fn group4_dispatch_matches_all_4096_opcodes() {
        for op in 0x4000u16..=0x4FFF {
            assert_eq!(classify_new(op), classify_old(op), "mismatch at opcode 0x{:04X}", op);
        }
    }

    #[test]
    fn cond_table_matches_reference() {
        let mut cpu = crate::Cpu::new();
        for cc in 0..16u32 {
            for nzvc in 0..16u16 {
                cpu.sr = nzvc;
                let c = nzvc & crate::FLAG_C != 0;
                let v = nzvc & crate::FLAG_V != 0;
                let z = nzvc & crate::FLAG_Z != 0;
                let n = nzvc & crate::FLAG_N != 0;
                let expected = match cc {
                    0 => true,
                    1 => false,
                    2 => !c && !z,
                    3 => c || z,
                    4 => !c,
                    5 => c,
                    6 => !z,
                    7 => z,
                    8 => !v,
                    9 => v,
                    10 => !n,
                    11 => n,
                    12 => n == v,
                    13 => n != v,
                    14 => !z && n == v,
                    _ => z || n != v,
                };
                assert_eq!(cpu.cond(cc), expected, "cc={cc} nzvc={nzvc:#x}");
            }
        }
    }

    #[test]
    fn branchless_add_sub_match_reference() {
        use crate::{FLAG_C, FLAG_N, FLAG_V, FLAG_X, FLAG_Z};
        let mut cpu = crate::Cpu::new();

        // Exhaustive 8-bit add/sub across all X/Z combinations.
        for x in 0..=1u32 {
            for z_in in [0u16, FLAG_Z] {
                let init_sr = 0x2000 | z_in | if x != 0 { FLAG_X } else { 0 };
                for src in 0..=255u32 {
                    for dst in 0..=255u32 {
                        let m = 0xFFu32;
                        let msb = 0x80u32;
                        let s = src & msb != 0;
                        let d = dst & msb != 0;

                        // add_core
                        for addx in [false, true] {
                            let ax = if addx { x } else { 0 };
                            if addx {
                                cpu.sr = init_sr;
                                let r = cpu.add_core(src, dst, ax, crate::Size::Byte, true);
                                let exp_r = dst.wrapping_add(src).wrapping_add(ax) & m;
                                let rb = exp_r & msb != 0;
                                let c = (s && d) || (!rb && d) || (s && !rb);
                                let v = (s && d && !rb) || (!s && !d && rb);
                                let mut exp_sr = 0x2000;
                                if c { exp_sr |= FLAG_C | FLAG_X; }
                                if v { exp_sr |= FLAG_V; }
                                if rb { exp_sr |= FLAG_N; }
                                if exp_r == 0 { exp_sr |= z_in; }
                                assert_eq!((r, cpu.sr), (exp_r, exp_sr), "addx s={src} d={dst} x={ax} z={z_in}");
                            } else {
                                cpu.sr = init_sr;
                                let r = cpu.add_core(src, dst, 0, crate::Size::Byte, false);
                                let exp_r = dst.wrapping_add(src) & m;
                                let rb = exp_r & msb != 0;
                                let c = (s && d) || (!rb && d) || (s && !rb);
                                let v = (s && d && !rb) || (!s && !d && rb);
                                let mut exp_sr = 0x2000;
                                if c { exp_sr |= FLAG_C | FLAG_X; }
                                if v { exp_sr |= FLAG_V; }
                                if rb { exp_sr |= FLAG_N; }
                                if exp_r == 0 { exp_sr |= FLAG_Z; }
                                assert_eq!((r, cpu.sr), (exp_r, exp_sr), "add s={src} d={dst}");
                            }
                        }

                        // sub_core (Sub, Cmp, Subx)
                        for mode in [super::SubMode::Sub, super::SubMode::Cmp, super::SubMode::Subx] {
                            let sx = if matches!(mode, super::SubMode::Subx) { x } else { 0 };
                            cpu.sr = init_sr;
                            let r = cpu.sub_core(src, dst, sx, crate::Size::Byte, mode);
                            let exp_r = dst.wrapping_sub(src).wrapping_sub(sx) & m;
                            let rb = exp_r & msb != 0;
                            let c = (s && !d) || (rb && !d) || (s && rb);
                            let v = (!s && d && !rb) || (s && !d && rb);
                            let mut exp_sr = 0x2000;
                            if c { exp_sr |= FLAG_C; }
                            if v { exp_sr |= FLAG_V; }
                            if rb { exp_sr |= FLAG_N; }
                            match mode {
                                super::SubMode::Sub => {
                                    if c { exp_sr |= FLAG_X; }
                                    if exp_r == 0 { exp_sr |= FLAG_Z; }
                                }
                                super::SubMode::Cmp => {
                                    exp_sr |= init_sr & FLAG_X;
                                    if exp_r == 0 { exp_sr |= FLAG_Z; }
                                }
                                super::SubMode::Subx => {
                                    if c { exp_sr |= FLAG_X; }
                                    if exp_r == 0 { exp_sr |= z_in; }
                                }
                            }
                            assert_eq!((r, cpu.sr), (exp_r, exp_sr), "sub s={src} d={dst} x={sx} z={z_in}");
                        }
                    }
                }
            }
        }

        // Edge patterns for Word and Long.
        let w_vals = [0u32, 1, 0x7FFF, 0x8000, 0xFFFF];
        for &src in &w_vals {
            for &dst in &w_vals {
                for x in [0u32, 1] {
                    cpu.sr = if x != 0 { FLAG_X } else { 0 };
                    let r = cpu.add_core(src, dst, x, crate::Size::Word, true);
                    let exp = dst.wrapping_add(src).wrapping_add(x) & 0xFFFF;
                    assert_eq!(r, exp);
                    let c = (src + dst + x) > 0xFFFF;
                    assert_eq!((cpu.sr & FLAG_C) != 0, c);
                }
            }
        }
        let l_vals = [0u32, 1, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF];
        for &src in &l_vals {
            for &dst in &l_vals {
                for x in [0u32, 1] {
                    cpu.sr = if x != 0 { FLAG_X } else { 0 };
                    let r = cpu.sub_core(src, dst, x, crate::Size::Long, super::SubMode::Subx);
                    let exp = dst.wrapping_sub(src).wrapping_sub(x);
                    assert_eq!(r, exp);
                    let c = (dst as u64) < (src as u64) + (x as u64);
                    assert_eq!((cpu.sr & FLAG_C) != 0, c);
                }
            }
        }
    }

    #[test]
    fn shift_o1_matches_reference() {
        use crate::{FLAG_C, FLAG_N, FLAG_V, FLAG_X, FLAG_Z, Size};
        fn ref_shift(sr_in: u16, kind: u32, left: bool, v: u32, count: u32, size: Size) -> (u32, u16) {
            let msb = size.msb();
            let mask = size.mask();
            let mut v = v & mask;
            let mut x = sr_in & FLAG_X != 0;
            let mut c = false;
            let mut ovf = false;
            match kind {
                0 | 1 => {
                    for _ in 0..count {
                        if left {
                            let before = v & msb != 0;
                            c = before;
                            v = (v << 1) & mask;
                            if kind == 0 && (v & msb != 0) != before {
                                ovf = true;
                            }
                        } else {
                            c = v & 1 != 0;
                            let sign = if kind == 0 { v & msb } else { 0 };
                            v = (v >> 1) | sign;
                        }
                    }
                    if count > 0 {
                        x = c;
                    }
                }
                2 => {
                    for _ in 0..count {
                        if left {
                            let out = v & msb != 0;
                            v = ((v << 1) | x as u32) & mask;
                            x = out;
                        } else {
                            let out = v & 1 != 0;
                            v = (v >> 1) | if x { msb } else { 0 };
                            x = out;
                        }
                    }
                    c = x;
                }
                _ => {
                    for _ in 0..count {
                        if left {
                            let out = v & msb != 0;
                            v = ((v << 1) | out as u32) & mask;
                            c = out;
                        } else {
                            let out = v & 1 != 0;
                            v = (v >> 1) | if out { msb } else { 0 };
                            c = out;
                        }
                    }
                }
            }
            let mut ccr = 0;
            if x { ccr |= FLAG_X; }
            if c { ccr |= FLAG_C; }
            if ovf { ccr |= FLAG_V; }
            if v & msb != 0 { ccr |= FLAG_N; }
            if v == 0 { ccr |= FLAG_Z; }
            (v, (sr_in & 0xFF00) | ccr)
        }

        let patterns: [u32; 12] = [
            0x0000_0000, 0x0000_0001, 0x0000_0002, 0x0000_0040,
            0x0000_007F, 0x0000_0080, 0x0000_00C0, 0x0000_00FF,
            0x0000_8001, 0x7FFF_FFFF, 0x8000_0000, 0xA5C3_96F1,
        ];
        let mut cpu = crate::Cpu::new();
        for size in [Size::Byte, Size::Word, Size::Long] {
            for kind in 0..4u32 {
                for left in [false, true] {
                    for x_in in [false, true] {
                        let sr_in = 0x2600 | if x_in { FLAG_X } else { 0 } | FLAG_C | FLAG_V | FLAG_Z;
                        for &pat in &patterns {
                            for count in 0..=63u32 {
                                cpu.sr = sr_in;
                                let got = (cpu.shift(kind, left, pat, count, size), cpu.sr);
                                let exp = ref_shift(sr_in, kind, left, pat, count, size);
                                assert_eq!(
                                    got, exp,
                                    "mismatch kind={kind} left={left} size={size:?} x={x_in} pat={pat:#x} count={count}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn packed_ea_and_move_dest_time_match_reference() {
        use crate::Size;
        for size in [Size::Byte, Size::Word, Size::Long] {
            let long = size.is_long();
            for mode in 0..8u32 {
                for reg in 0..8u32 {
                    let idx = crate::ea::mode_index(mode, reg);
                    let (ea_bw, ea_l) = match idx {
                        0 | 1 => (0, 0),
                        2 | 3 => (4, 8),
                        4 => (6, 10),
                        5 => (8, 12),
                        6 => (10, 14),
                        7 => (8, 12),
                        8 => (12, 16),
                        9 => (8, 12),
                        10 => (10, 14),
                        11 => (4, 8),
                        _ => (0, 0),
                    };
                    assert_eq!(crate::ea::ea_time(mode, reg, size), if long { ea_l } else { ea_bw });

                    let (md_bw, md_l) = match idx {
                        0 | 1 => (0, 0),
                        2 | 3 | 4 => (4, 8),
                        5 => (8, 12),
                        6 => (10, 14),
                        7 => (8, 12),
                        8 => (12, 16),
                        _ => (0, 0),
                    };
                    assert_eq!(super::move_dest_time(mode, reg, size), if long { md_l } else { md_bw });
                }
            }
        }
    }
}

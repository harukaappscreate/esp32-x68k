//! Effective addressing.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::{Bus, Cpu, R};

/// Operand size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Byte,
    Word,
    Long,
}

impl Size {
    #[inline(always)]
    pub const fn mask(self) -> u32 {
        match self {
            Size::Byte => 0xFF,
            Size::Word => 0xFFFF,
            Size::Long => 0xFFFF_FFFF,
        }
    }
    #[inline(always)]
    pub const fn msb(self) -> u32 {
        match self {
            Size::Byte => 0x80,
            Size::Word => 0x8000,
            Size::Long => 0x8000_0000,
        }
    }
    #[inline(always)]
    pub const fn bits(self) -> u32 {
        match self {
            Size::Byte => 8,
            Size::Word => 16,
            Size::Long => 32,
        }
    }
    #[inline(always)]
    pub const fn is_long(self) -> bool {
        matches!(self, Size::Long)
    }
    /// Decode the common 2-bit size field (00 = byte, 01 = word, 10 = long).
    #[inline(always)]
    pub(crate) const fn from_bits(b: u32) -> Option<Size> {
        match b & 3 {
            0 => Some(Size::Byte),
            1 => Some(Size::Word),
            2 => Some(Size::Long),
            _ => None,
        }
    }
    #[inline(always)]
    pub(crate) fn sext(self, v: u32) -> u32 {
        match self {
            Size::Byte => v as u8 as i8 as i32 as u32,
            Size::Word => v as u16 as i16 as i32 as u32,
            Size::Long => v,
        }
    }
}

/// A resolved effective address.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Ea {
    D(usize),
    A(usize),
    Mem(u32),
    Imm(u32),
}

// Addressing mode classes (bit set over the 12 mode indexes below).
pub(crate) const M_DN: u16 = 1 << 0;
pub(crate) const M_AN: u16 = 1 << 1;
pub(crate) const M_IND: u16 = 1 << 2;
pub(crate) const M_POST: u16 = 1 << 3;
pub(crate) const M_PRE: u16 = 1 << 4;
pub(crate) const M_D16: u16 = 1 << 5;
pub(crate) const M_IDX: u16 = 1 << 6;
pub(crate) const M_ABSW: u16 = 1 << 7;
pub(crate) const M_ABSL: u16 = 1 << 8;
pub(crate) const M_PCD: u16 = 1 << 9;
pub(crate) const M_PCX: u16 = 1 << 10;
pub(crate) const M_IMM: u16 = 1 << 11;

pub(crate) const ALL: u16 = 0x0FFF;
pub(crate) const DATA: u16 = ALL & !M_AN;
pub(crate) const ALTERABLE: u16 = M_DN | M_AN | M_IND | M_POST | M_PRE | M_D16 | M_IDX | M_ABSW | M_ABSL;
pub(crate) const DATA_ALT: u16 = ALTERABLE & !M_AN;
pub(crate) const MEM_ALT: u16 = ALTERABLE & !(M_DN | M_AN);
pub(crate) const CONTROL: u16 = M_IND | M_D16 | M_IDX | M_ABSW | M_ABSL | M_PCD | M_PCX;

/// Pseudo mode index: stack PC + 2 on a fault (CMPM, ADDX/SUBX -(An),
/// MOVEM, UNLK).
pub(crate) const EA_PLUS2: u8 = 13;

/// Index 0..=11 of a mode/register pair, or 12 if invalid.
#[inline(always)]
pub(crate) const fn mode_index(mode: u32, reg: u32) -> u32 {
    if mode < 7 {
        mode
    } else if reg <= 4 {
        7 + reg
    } else {
        12
    }
}

#[inline(always)]
pub(crate) const fn ea_ok(mode: u32, reg: u32, class: u16) -> bool {
    let i = mode_index(mode, reg);
    i < 12 && (class >> i) & 1 != 0
}

/// Effective address calculation time (cycles, including the operand read
/// for memory operands) from the MC68000 User's Manual.
/// Packed as 4-bit nibbles storing `cycles / 2` for mode index 0..=12.
#[inline(always)]
pub(crate) const fn ea_time(mode: u32, reg: u32, size: Size) -> u32 {
    const EA_TIME_BW: u64 = 0x0_2546_4543_2200;
    const EA_TIME_L: u64 = 0x0_4768_6765_4400;
    let tbl = if size.is_long() { EA_TIME_L } else { EA_TIME_BW };
    let idx = mode_index(mode, reg);
    (((tbl >> (idx * 4)) & 0xF) as u32) << 1
}

impl Cpu {
    #[inline(always)]
    pub(crate) fn index_value(&self, ext: u32) -> u32 {
        let r = ((ext >> 12) & 7) as usize;
        let v = if ext & 0x8000 != 0 { self.a[r] } else { self.d[r] };
        if ext & 0x0800 != 0 {
            v
        } else {
            v as u16 as i16 as i32 as u32
        }
    }

    /// Resolve an effective address, keeping the common register and `(An)`
    /// modes inline and delegating modes 3..=7 to `ea_slow`.
    #[inline(always)]
    pub(crate) fn ea<B: Bus>(&mut self, bus: &mut B, mode: u32, reg: u32, size: Size) -> R<Ea> {
        match mode {
            0 => Ok(Ea::D(reg as usize)),
            1 => Ok(Ea::A(reg as usize)),
            2 => {
                self.ea_last = 2;
                self.ea_prog = false;
                self.ea_last_long = size.is_long();
                Ok(Ea::Mem(self.a[(reg & 7) as usize]))
            }
            _ => self.ea_slow(bus, mode, reg, size),
        }
    }

    /// Resolve modes 3..=7. Performs the side effects of `(An)+` and `-(An)`,
    /// and fetches extension words.
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn ea_slow<B: Bus>(&mut self, bus: &mut B, mode: u32, reg: u32, size: Size) -> R<Ea> {
        let r = (reg & 7) as usize;
        let idx = mode_index(mode, reg) as u8;
        self.ea_last = idx;
        self.ea_prog = idx == 9 || idx == 10;
        self.ea_last_long = size.is_long();
        Ok(match mode {
            3 => {
                let addr = self.a[r];
                self.ea_undo_reg = r as u8;
                self.ea_undo_val = addr;
                let inc = if size == Size::Byte && r == 7 { 2 } else { size_bytes(size) };
                self.a[r] = addr.wrapping_add(inc);
                Ea::Mem(addr)
            }
            4 => {
                self.ea_undo_reg = r as u8;
                self.ea_undo_val = self.a[r];
                let dec = if size == Size::Byte && r == 7 { 2 } else { size_bytes(size) };
                self.tick(2);
                let addr = self.a[r].wrapping_sub(dec);
                self.a[r] = addr;
                Ea::Mem(addr)
            }
            5 => {
                let d = self.fetch16(bus)? as i16 as i32 as u32;
                Ea::Mem(self.a[r].wrapping_add(d))
            }
            6 => {
                let ext = self.fetch16(bus)? as u32;
                self.tick(2);
                let d = ext as u8 as i8 as i32 as u32;
                Ea::Mem(self.a[r].wrapping_add(d).wrapping_add(self.index_value(ext)))
            }
            _ => match reg {
                0 => Ea::Mem(self.fetch16(bus)? as i16 as i32 as u32),
                1 => Ea::Mem(self.fetch32(bus)?),
                2 => {
                    let base = self.pc;
                    let d = self.fetch16(bus)? as i16 as i32 as u32;
                    Ea::Mem(base.wrapping_add(d))
                }
                3 => {
                    let base = self.pc;
                    let ext = self.fetch16(bus)? as u32;
                    self.tick(2);
                    let d = ext as u8 as i8 as i32 as u32;
                    Ea::Mem(base.wrapping_add(d).wrapping_add(self.index_value(ext)))
                }
                _ => match size {
                    Size::Byte => Ea::Imm(self.fetch16(bus)? as u32 & 0xFF),
                    Size::Word => Ea::Imm(self.fetch16(bus)? as u32),
                    Size::Long => Ea::Imm(self.fetch32(bus)?),
                },
            },
        })
    }

    #[inline(always)]
    pub(crate) fn read_ea<B: Bus>(&mut self, bus: &mut B, ea: Ea, size: Size) -> R<u32> {
        match ea {
            Ea::D(r) => Ok(self.d[r & 7] & size.mask()),
            Ea::A(r) => Ok(self.a[r & 7] & size.mask()),
            Ea::Imm(v) => Ok(v),
            Ea::Mem(addr) => self.read_mem(bus, addr, size),
        }
    }

    #[inline(always)]
    pub(crate) fn read_mem<B: Bus>(&mut self, bus: &mut B, addr: u32, size: Size) -> R<u32> {
        match size {
            Size::Byte => Ok(self.read8(bus, addr)? as u32),
            Size::Word => Ok(self.read16(bus, addr)? as u32),
            Size::Long => self.read32(bus, addr),
        }
    }

    #[inline(always)]
    pub(crate) fn write_mem<B: Bus>(&mut self, bus: &mut B, addr: u32, size: Size, v: u32) -> R<()> {
        match size {
            Size::Byte => self.write8(bus, addr, v as u8),
            Size::Word => self.write16(bus, addr, v as u16),
            Size::Long => self.write32(bus, addr, v),
        }
    }

    #[inline(always)]
    pub(crate) fn write_ea<B: Bus>(&mut self, bus: &mut B, ea: Ea, size: Size, v: u32) -> R<()> {
        match ea {
            Ea::D(r) => {
                self.set_d(r, size, v);
                Ok(())
            }
            Ea::A(r) => {
                // Address register destinations always take the full,
                // sign-extended value.
                self.a[r & 7] = size.sext(v);
                Ok(())
            }
            Ea::Mem(addr) => self.write_mem(bus, addr, size, v),
            Ea::Imm(_) => Ok(()),
        }
    }

    #[inline(always)]
    pub(crate) fn set_d(&mut self, r: usize, size: Size, v: u32) {
        let r = r & 7;
        let m = size.mask();
        self.d[r] = (self.d[r] & !m) | (v & m);
    }

    /// Read an operand: resolve and read in one go, keeping `Dn`, `An`, and
    /// `(An)` inline.
    #[inline(always)]
    pub(crate) fn read_operand<B: Bus>(&mut self, bus: &mut B, mode: u32, reg: u32, size: Size) -> R<u32> {
        match mode {
            0 => Ok(self.d[(reg & 7) as usize] & size.mask()),
            1 => Ok(self.a[(reg & 7) as usize] & size.mask()),
            2 => {
                self.ea_last = 2;
                self.ea_prog = false;
                self.ea_last_long = size.is_long();
                self.read_mem(bus, self.a[(reg & 7) as usize], size)
            }
            _ => self.read_operand_slow(bus, mode, reg, size),
        }
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn read_operand_slow<B: Bus>(&mut self, bus: &mut B, mode: u32, reg: u32, size: Size) -> R<u32> {
        let r = (reg & 7) as usize;
        let idx = mode_index(mode, reg) as u8;
        self.ea_last = idx;
        self.ea_prog = idx == 9 || idx == 10;
        self.ea_last_long = size.is_long();
        let addr = match mode {
            3 => {
                let addr = self.a[r];
                self.ea_undo_reg = r as u8;
                self.ea_undo_val = addr;
                let inc = if size == Size::Byte && r == 7 { 2 } else { size_bytes(size) };
                self.a[r] = addr.wrapping_add(inc);
                addr
            }
            4 => {
                self.ea_undo_reg = r as u8;
                self.ea_undo_val = self.a[r];
                let dec = if size == Size::Byte && r == 7 { 2 } else { size_bytes(size) };
                self.tick(2);
                let addr = self.a[r].wrapping_sub(dec);
                self.a[r] = addr;
                addr
            }
            5 => {
                let d = self.fetch16(bus)? as i16 as i32 as u32;
                self.a[r].wrapping_add(d)
            }
            6 => {
                let ext = self.fetch16(bus)? as u32;
                self.tick(2);
                let d = ext as u8 as i8 as i32 as u32;
                self.a[r].wrapping_add(d).wrapping_add(self.index_value(ext))
            }
            _ => match reg {
                0 => self.fetch16(bus)? as i16 as i32 as u32,
                1 => self.fetch32(bus)?,
                2 => {
                    let base = self.pc;
                    let d = self.fetch16(bus)? as i16 as i32 as u32;
                    base.wrapping_add(d)
                }
                3 => {
                    let base = self.pc;
                    let ext = self.fetch16(bus)? as u32;
                    self.tick(2);
                    let d = ext as u8 as i8 as i32 as u32;
                    base.wrapping_add(d).wrapping_add(self.index_value(ext))
                }
                _ => {
                    return match size {
                        Size::Byte => Ok(self.fetch16(bus)? as u32 & 0xFF),
                        Size::Word => Ok(self.fetch16(bus)? as u32),
                        Size::Long => self.fetch32(bus),
                    };
                }
            },
        };
        self.read_mem(bus, addr, size)
    }
}

#[inline(always)]
pub(crate) const fn size_bytes(size: Size) -> u32 {
    match size {
        Size::Byte => 1,
        Size::Word => 2,
        Size::Long => 4,
    }
}

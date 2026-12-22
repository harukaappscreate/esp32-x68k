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

/// `Cpu::ea_info`: stack PC + 2 on a fault (CMPM, ADDX/SUBX -(An), MOVEM,
/// UNLK).
pub(crate) const EA_PLUS2: u32 = 0x80;

/// Mode/register field of an immediate operand.
const IMMEDIATE: u32 = 0x3C;

/// An operand in one word: size, mode and register.
#[inline(always)]
pub(crate) fn ea_info(mode: u32, reg: u32, size: Size) -> u32 {
    ((size as u32) << 8) | (mode << 3) | reg
}

/// Tables indexed by the 6-bit mode/register field of an opcode. They live
/// in internal RAM on the ESP32 because nearly every instruction uses them.
macro_rules! hot_table {
    ($(#[$m:meta])* $name:ident: [$t:ty; $n:expr] = $i:ident => $e:expr) => {
        $(#[$m])*
        #[cfg_attr(target_arch = "xtensa", link_section = ".data")]
        pub(crate) static $name: [$t; $n] = {
            let mut t = [0; $n];
            let mut $i = 0u32;
            while $i < $n {
                t[$i as usize] = $e;
                $i += 1;
            }
            t
        };
    };
}
pub(crate) use hot_table;

hot_table! {
    /// `1 << mode_index`, or 0 for an invalid mode.
    EA_CLASS: [u16; 64] = i => {
        let m = mode_index(i >> 3, i & 7);
        if m < 12 { 1 << m } else { 0 }
    }
}
hot_table! {
    /// `ea_time_calc` for byte and word operands, then for long ones.
    EA_TIME: [u8; 128] = i => {
        ea_time_calc((i >> 3) & 7, i & 7, if i < 64 { Size::Word } else { Size::Long }) as u8
    }
}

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
pub(crate) fn ea_ok(mode: u32, reg: u32, class: u16) -> bool {
    EA_CLASS[(((mode & 7) << 3) | (reg & 7)) as usize] & class != 0
}

/// `ea_time_calc` by table.
#[inline(always)]
pub(crate) fn ea_time(mode: u32, reg: u32, size: Size) -> u32 {
    let long = if size.is_long() { 64 } else { 0 };
    EA_TIME[(long | ((mode & 7) << 3) | (reg & 7)) as usize] as u32
}

/// Effective address calculation time (cycles, including the operand read
/// for memory operands) from the MC68000 User's Manual.
/// Packed as 4-bit nibbles storing `cycles / 2` for mode index 0..=12.
pub(crate) const fn ea_time_calc(mode: u32, reg: u32, size: Size) -> u32 {
    const EA_TIME_BW: u64 = 0x0_2546_4543_2200;
    const EA_TIME_L: u64 = 0x0_4768_6765_4400;
    let tbl = if size.is_long() { EA_TIME_L } else { EA_TIME_BW };
    let idx = mode_index(mode, reg);
    (((tbl >> (idx * 4)) & 0xF) as u32) << 1
}

impl Cpu {
    /// Remember the operand being accessed, for the exception frame of an
    /// address or bus error (decoded only then).
    #[inline(always)]
    pub(crate) fn note_ea(&mut self, mode: u32, reg: u32, size: Size) {
        self.ea_info = ea_info(mode, reg, size);
    }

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
                self.note_ea(mode, reg, size);
                Ok(Ea::Mem(self.a[(reg & 7) as usize]))
            }
            _ => self.ea_slow(bus, mode, reg, size),
        }
    }

    /// Resolve modes 3..=7. Performs the side effects of `(An)+` and `-(An)`,
    /// and fetches extension words.
    #[inline(always)]
    pub(crate) fn ea_slow<B: Bus>(&mut self, bus: &mut B, mode: u32, reg: u32, size: Size) -> R<Ea> {
        let field = (mode << 3) | reg;
        if field == IMMEDIATE {
            self.note_ea(mode, reg, size);
            return Ok(Ea::Imm(self.immediate(bus, size)?));
        }
        Ok(Ea::Mem(self.ea_mem(bus, field, size)?))
    }

    /// Address of a memory operand, modes 3..=7 (not immediate).
    #[inline(always)]
    pub(crate) fn ea_mem<B: Bus>(&mut self, bus: &mut B, field: u32, size: Size) -> R<u32> {
        match size {
            Size::Byte => self.ea_mem_sized::<0, _>(bus, field),
            Size::Word => self.ea_mem_sized::<1, _>(bus, field),
            Size::Long => self.ea_mem_sized::<2, _>(bus, field),
        }
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn ea_mem_sized<const SZ: u32, B: Bus>(&mut self, bus: &mut B, field: u32) -> R<u32> {
        self.ea_info = (SZ << 8) | field;
        self.ea_addr::<SZ, _>(bus, field)
    }

    /// `(An)+`: the address, and step the register.
    #[inline(always)]
    pub(crate) fn post_increment(&mut self, reg: u32, size: Size) -> u32 {
        self.note_ea(3, reg, size);
        let r = (reg & 7) as usize;
        let addr = self.a[r];
        self.a[r] = addr.wrapping_add(step_bytes(size, r));
        addr
    }

    /// Immediate operand.
    #[inline(always)]
    fn immediate<B: Bus>(&mut self, bus: &mut B, size: Size) -> R<u32> {
        let w = self.fetch16(bus)?;
        Ok(match size {
            Size::Byte => w & 0xFF,
            Size::Word => w,
            Size::Long => (w << 16) | self.fetch16(bus)?,
        })
    }

    #[inline(always)]
    fn ea_addr<const SZ: u32, B: Bus>(&mut self, bus: &mut B, field: u32) -> R<u32> {
        let r = (field & 7) as usize;
        match field >> 3 {
            3 => {
                let addr = self.a[r];
                self.a[r] = addr.wrapping_add(step_bytes(size_of_bits(SZ), r));
                Ok(addr)
            }
            4 => {
                self.tick(2);
                let addr = self.a[r].wrapping_sub(step_bytes(size_of_bits(SZ), r));
                self.a[r] = addr;
                Ok(addr)
            }
            5 => {
                let d = self.fetch16(bus)? as i16 as i32 as u32;
                Ok(self.a[r].wrapping_add(d))
            }
            6 => {
                let base = self.a[r];
                self.indexed(bus, base)
            }
            _ => {
                let base = self.pc;
                match r {
                    0 => Ok(self.fetch16(bus)? as i16 as i32 as u32),
                    1 => self.fetch32(bus),
                    2 => Ok(base.wrapping_add(self.fetch16(bus)? as i16 as i32 as u32)),
                    _ => self.indexed(bus, base),
                }
            }
        }
    }

    /// `base + d8 + Xn` with the brief extension word at the PC.
    #[inline(always)]
    fn indexed<B: Bus>(&mut self, bus: &mut B, base: u32) -> R<u32> {
        let ext = self.fetch16(bus)?;
        self.tick(2);
        let d = ext as u8 as i8 as i32 as u32;
        Ok(base.wrapping_add(d).wrapping_add(self.index_value(ext)))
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
            Size::Byte => self.read8(bus, addr),
            Size::Word => self.read16(bus, addr),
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
                self.note_ea(mode, reg, size);
                self.read_mem(bus, self.a[(reg & 7) as usize], size)
            }
            _ => {
                let field = (mode << 3) | reg;
                match size {
                    Size::Byte => self.read_operand_slow::<0, _>(bus, field),
                    Size::Word => self.read_operand_slow::<1, _>(bus, field),
                    Size::Long => self.read_operand_slow::<2, _>(bus, field),
                }
            }
        }
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn read_operand_slow<const SZ: u32, B: Bus>(&mut self, bus: &mut B, field: u32) -> R<u32> {
        let size = size_of_bits(SZ);
        self.ea_info = (SZ << 8) | field;
        if field == IMMEDIATE {
            return self.immediate(bus, size);
        }
        let addr = self.ea_addr::<SZ, _>(bus, field)?;
        self.read_mem(bus, addr, size)
    }
}

#[inline(always)]
pub(crate) const fn size_bytes(size: Size) -> u32 {
    1 << size as u32
}

#[inline(always)]
const fn size_of_bits(b: u32) -> Size {
    match b {
        0 => Size::Byte,
        1 => Size::Word,
        _ => Size::Long,
    }
}

/// Step of `(An)+` and `-(An)`: A7 stays even.
#[inline(always)]
pub(crate) const fn step_bytes(size: Size, r: usize) -> u32 {
    if matches!(size, Size::Byte) && r == 7 {
        2
    } else {
        size_bytes(size)
    }
}

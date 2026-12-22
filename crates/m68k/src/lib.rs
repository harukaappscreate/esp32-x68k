//! MC68000 CPU core.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! `no_std`, no allocation. The core is generic over a [`Bus`] so that the
//! memory map of the host machine is monomorphized into the interpreter.
//!
//! Design notes
//! - Address and data registers and the PC are kept as full 32-bit values.
//!   Only the address that goes out on the bus is masked to 24 bits.
//! - Bus errors and address errors abort the current instruction through
//!   `Result<_, Abort>`; the details of the fault are kept in the CPU.
//! - Instruction timing follows the MC68000 User's Manual tables and is
//!   checked against SingleStepTests/m68000.

#![no_std]

mod ea;
mod idle;
mod ops;

pub use ea::Size;

/// Error returned by the bus when nothing answers at an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusError;

/// Response of the bus to an interrupt acknowledge cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntAck {
    /// The device supplies a vector number.
    Vector(u8),
    /// Use the autovector for the level (24 + level).
    Autovector,
    /// Nobody answered: spurious interrupt (vector 24).
    Spurious,
}

/// The memory/IO side of the CPU. Addresses are already masked to 24 bits.
/// Word accesses are always at even addresses (the CPU raises address
/// errors before calling the bus).
pub trait Bus {
    fn read_byte(&mut self, addr: u32) -> Result<u8, BusError>;
    fn read_word(&mut self, addr: u32) -> Result<u16, BusError>;
    fn write_byte(&mut self, addr: u32, val: u8) -> Result<(), BusError>;
    fn write_word(&mut self, addr: u32, val: u16) -> Result<(), BusError>;
    /// Called by the RESET instruction (asserts the RESET line).
    fn reset_instruction(&mut self) {}
    /// Interrupt acknowledge for `level` (1..=7).
    fn int_ack(&mut self, _level: u8) -> IntAck {
        IntAck::Autovector
    }
    /// Called by [`Cpu::run`] before each instruction with the current
    /// cycle count, so that devices can compute their state lazily.
    #[inline(always)]
    fn set_time(&mut self, _now: u64) {}
    /// [`Cpu::run`] returns once the cycle count reaches this value. A
    /// device whose state changed (interrupt, new event) lowers it to stop
    /// the CPU after the current instruction.
    #[inline(always)]
    fn deadline(&self) -> u64 {
        u64::MAX
    }
    /// Begin a run slice starting at `base` cycles and spanning at most `span` cycles.
    #[inline(always)]
    fn start_slice(&mut self, base: u64, _span: u32) {
        self.set_time(base);
    }
    /// `slice_limit` never exceeds the span given to `start_slice`.
    const LIMIT_WITHIN_SLICE: bool = false;
    /// Remaining relative cycle limit for the current slice (0 forces exit).
    #[inline(always)]
    fn slice_limit(&self) -> u32 {
        u32::MAX
    }
    #[inline(always)]
    fn read_byte_at(&mut self, addr: u32, _delta: u32) -> Result<u8, BusError> {
        self.read_byte(addr)
    }
    #[inline(always)]
    fn read_word_at(&mut self, addr: u32, _delta: u32) -> Result<u16, BusError> {
        self.read_word(addr)
    }
    #[inline(always)]
    fn write_byte_at(&mut self, addr: u32, val: u8, _delta: u32) -> Result<(), BusError> {
        self.write_byte(addr, val)
    }
    #[inline(always)]
    fn write_word_at(&mut self, addr: u32, val: u16, _delta: u32) -> Result<(), BusError> {
        self.write_word(addr, val)
    }
    #[inline(always)]
    fn try_read_word_fast(&self, _addr: u32) -> Option<u16> {
        None
    }
    /// For skipping idle loops: if reading `size` bytes at `addr` has no
    /// side effect that matters and keeps giving the same value, as long as
    /// the CPU writes nothing, returns the slice-relative cycle up to which
    /// this holds (`u32::MAX`: for the whole slice). `bit` is the only bit
    /// the program looks at, if known. 0 = cannot tell; never skip.
    /// The flag asks for one whole pass to be executed after skipping,
    /// because reads leave a trace in the device (a latched input).
    fn stable_until(&self, _addr: u32, _size: u32, _bit: Option<u32>, _delta: u32) -> (u32, bool) {
        (0, false)
    }
    #[inline(always)]
    fn try_read_long_fast(&mut self, _addr: u32) -> Option<u32> {
        None
    }
    #[inline(always)]
    fn try_write_long_fast(&mut self, _addr: u32, _val: u32) -> bool {
        false
    }
    #[inline(always)]
    fn try_read_byte_fast(&self, _addr: u32) -> Option<u8> {
        None
    }
    #[inline(always)]
    fn try_write_byte_fast(&mut self, _addr: u32, _val: u8) -> bool {
        false
    }
    #[inline(always)]
    fn try_write_word_fast(&mut self, _addr: u32, _val: u16) -> bool {
        false
    }
    /// Long write to a device where both words can be written at once
    /// without a bus error. `false`: write it word by word.
    #[inline(always)]
    fn try_write_long_io(&mut self, _addr: u32, _val: u32) -> bool {
        false
    }
    /// Memory at `addr` (even, 24 bits) that keeps only the low byte of every
    /// word, and does nothing else when it is written to: these bytes of
    /// `words` words (1 to 32), all of which are going to be written.
    #[inline(always)]
    fn low_bytes(&mut self, _addr: u32, _words: u32) -> Option<&mut [u8]> {
        None
    }
}

/// A word address with none of these bits set is even and has no garbage in
/// the byte that the 68000 does not output.
const WORD_CHECK: u32 = 0xFF00_0001;

/// Marker for an aborted instruction (bus error / address error).
#[derive(Debug, Clone, Copy)]
pub struct Abort;
pub(crate) type R<T> = Result<T, Abort>;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Fault {
    pub addr: u32,
    /// PC value to stack.
    pub pc: u32,
    pub read: bool,
    /// Instruction fetch (kept for debugging; the stacked I/N bit reads 0).
    #[allow(dead_code)]
    pub instr: bool,
    pub fc: u8,
    pub address_error: bool,
    pub ir_override: bool,
}

// Condition code bits.
pub const FLAG_C: u16 = 0x0001;
pub const FLAG_V: u16 = 0x0002;
pub const FLAG_Z: u16 = 0x0004;
pub const FLAG_N: u16 = 0x0008;
pub const FLAG_X: u16 = 0x0010;
pub const SR_S: u16 = 0x2000;
pub const SR_T: u16 = 0x8000;
const SR_MASK: u16 = 0xA71F;

/// Exception vector numbers.
pub mod vector {
    pub const BUS_ERROR: u8 = 2;
    pub const ADDRESS_ERROR: u8 = 3;
    pub const ILLEGAL: u8 = 4;
    pub const ZERO_DIVIDE: u8 = 5;
    pub const CHK: u8 = 6;
    pub const TRAPV: u8 = 7;
    pub const PRIVILEGE: u8 = 8;
    pub const TRACE: u8 = 9;
    pub const LINE_A: u8 = 10;
    pub const LINE_F: u8 = 11;
    pub const SPURIOUS: u8 = 24;
    pub const AUTOVECTOR_BASE: u8 = 24;
    pub const TRAP_BASE: u8 = 32;
}

/// MC68000 register file and execution state.
#[repr(C)]
#[derive(Clone)]
pub struct Cpu {
    /// Address of the next instruction word to fetch (hot fields first for
    /// short `l32i.n`/`s32i.n` access on Xtensa).
    pub pc: u32,
    /// Cycles accumulated within the active `run` slice.
    pub(crate) slice_cycles: u32,
    /// Address of the instruction being executed.
    pub instr_pc: u32,
    sr: u16,
    /// Interrupt request level presented by the devices (0..=7).
    ipl: u8,
    nmi_latch: bool,
    /// Set when the run loop must re-check interrupts (SR or IPL changed).
    /// Grouped as 4 contiguous bytes (4-byte aligned) for a single-load check.
    pub(crate) irq_dirty: bool,
    trace_pending: bool,
    /// Set by STOP; cleared by an interrupt or reset.
    pub stopped: bool,
    /// Set on a double bus fault; only reset recovers.
    pub halted: bool,
    /// Total elapsed CPU clock cycles.
    pub cycles: u64,
    /// Data registers.
    pub d: [u32; 8],
    /// Address registers. `a[7]` is the active stack pointer.
    pub a: [u32; 8],
    /// The inactive stack pointer (USP while in supervisor mode, SSP in user mode).
    pub other_sp: u32,
    /// Opcode of the instruction being executed.
    pub ir: u16,
    pub(crate) fault: Fault,
    /// The last effective address resolved (bits 0-5: mode and register,
    /// 8-9: size, or `ea::EA_PLUS2`), used to reproduce the PC stacked by
    /// address errors.
    pub(crate) ea_info: u32,
    /// Bus/internal cycles spent so far in the current instruction
    /// (only maintained with the `ae-timing` feature).
    pub(crate) acc: u32,
    instr_start: u64,
    /// Target of the last short backward branch taken, and how many more
    /// times it must be taken in a row before the loop is watched.
    loop_pc: u32,
    loop_count: u32,
    idle: idle::Idle,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub const fn new() -> Self {
        Cpu {
            pc: 0,
            slice_cycles: 0,
            instr_pc: 0,
            sr: 0x2700,
            ipl: 0,
            nmi_latch: false,
            irq_dirty: true,
            trace_pending: false,
            stopped: false,
            halted: false,
            cycles: 0,
            d: [0; 8],
            a: [0; 8],
            other_sp: 0,
            ir: 0,
            fault: Fault {
                addr: 0,
                pc: 0,
                read: false,
                instr: false,
                fc: 0,
                address_error: false,
                ir_override: false,
            },
            ea_info: 0,
            acc: 0,
            instr_start: 0,
            loop_pc: 1,
            loop_count: 0,
            idle: idle::Idle::new(),
        }
    }

    #[inline(always)]
    pub(crate) fn add_cycles(&mut self, n: u32) {
        self.slice_cycles = self.slice_cycles.wrapping_add(n);
    }

    #[inline(always)]
    fn flush_cycles(&mut self) {
        self.cycles += self.slice_cycles as u64;
        self.slice_cycles = 0;
    }

    #[inline(always)]
    fn ctrl_word(&self) -> u32 {
        const OFF: usize = core::mem::offset_of!(Cpu, irq_dirty);
        const _: () = assert!(OFF % 4 == 0);
        const _: () = assert!(core::mem::offset_of!(Cpu, trace_pending) == OFF + 1);
        const _: () = assert!(core::mem::offset_of!(Cpu, stopped) == OFF + 2);
        const _: () = assert!(core::mem::offset_of!(Cpu, halted) == OFF + 3);
        unsafe { ((self as *const Self as *const u8).add(OFF) as *const u32).read() }
    }

    // ---------------------------------------------------------------
    // Status register
    // ---------------------------------------------------------------

    #[inline(always)]
    pub fn sr(&self) -> u16 {
        self.sr
    }

    #[inline(always)]
    pub fn ccr(&self) -> u16 {
        self.sr & 0x1F
    }

    #[inline(always)]
    pub(crate) fn set_ccr(&mut self, v: u16) {
        self.sr = (self.sr & 0xFF00) | (v & 0x1F);
    }

    #[inline(always)]
    pub fn supervisor(&self) -> bool {
        self.sr & SR_S != 0
    }

    /// Set the whole SR, swapping stack pointers if the S bit changes.
    pub fn set_sr(&mut self, v: u16) {
        let v = v & SR_MASK;
        let old_s = self.sr & SR_S;
        let new_s = v & SR_S;
        if old_s != new_s {
            core::mem::swap(&mut self.a[7], &mut self.other_sp);
        }
        if (v ^ self.sr) & 0x0700 != 0 || v & SR_T != 0 {
            // Look at the interrupt level and the T bit before the next
            // instruction.
            self.irq_dirty = true;
        }
        self.sr = v;
    }

    /// User stack pointer.
    pub fn usp(&self) -> u32 {
        if self.supervisor() {
            self.other_sp
        } else {
            self.a[7]
        }
    }
    /// Supervisor stack pointer.
    pub fn ssp(&self) -> u32 {
        if self.supervisor() {
            self.a[7]
        } else {
            self.other_sp
        }
    }
    pub fn set_usp(&mut self, v: u32) {
        if self.supervisor() {
            self.other_sp = v
        } else {
            self.a[7] = v
        }
    }
    pub fn set_ssp(&mut self, v: u32) {
        if self.supervisor() {
            self.a[7] = v
        } else {
            self.other_sp = v
        }
    }

    #[inline(always)]
    pub(crate) fn flag(&self, f: u16) -> bool {
        self.sr & f != 0
    }

    #[inline(always)]
    pub(crate) fn set_flag(&mut self, f: u16, on: bool) {
        if on {
            self.sr |= f
        } else {
            self.sr &= !f
        }
    }

    // ---------------------------------------------------------------
    // Interrupts
    // ---------------------------------------------------------------

    /// Present an interrupt request level from the devices.
    #[inline]
    pub fn set_ipl(&mut self, level: u8) {
        let level = level & 7;
        if level == 7 && self.ipl != 7 {
            self.nmi_latch = true;
        }
        if level != self.ipl {
            self.ipl = level;
            self.irq_dirty = true;
        }
    }

    pub fn ipl(&self) -> u8 {
        self.ipl
    }

    /// True if an interrupt would be taken before the next instruction.
    #[inline]
    pub fn interrupt_pending(&self) -> bool {
        let mask = ((self.sr >> 8) & 7) as u8;
        self.ipl > mask || (self.ipl == 7 && self.nmi_latch)
    }

    // ---------------------------------------------------------------
    // Reset / run
    // ---------------------------------------------------------------

    /// Hardware reset: SR = $2700, SSP and PC from vectors 0 and 1.
    pub fn reset<B: Bus>(&mut self, bus: &mut B) {
        self.sr = 0x2700;
        self.stopped = false;
        self.halted = false;
        self.trace_pending = false;
        self.nmi_latch = false;
        self.irq_dirty = true;
        let ssp = Self::raw_read_long(bus, 0).unwrap_or(0);
        let pc = Self::raw_read_long(bus, 4).unwrap_or(0);
        self.a[7] = ssp;
        self.pc = pc;
        self.cycles += 40;
    }

    fn raw_read_long<B: Bus>(bus: &mut B, addr: u32) -> Result<u32, BusError> {
        let hi = bus.read_word(addr & 0xFF_FFFE)? as u32;
        let lo = bus.read_word((addr + 2) & 0xFF_FFFE)? as u32;
        Ok((hi << 16) | lo)
    }

    /// Execute one instruction, or take one pending exception
    /// (interrupt / trace). Returns the number of cycles used.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> u32 {
        self.flush_cycles();
        let start = self.cycles;
        if self.halted {
            self.cycles += 4;
            return 4;
        }
        if self.trace_pending {
            self.trace_pending = false;
            self.exception(bus, vector::TRACE, self.pc, 34);
            self.flush_cycles();
            return (self.cycles - start) as u32;
        }
        if self.interrupt_pending() {
            self.service_interrupt(bus);
            self.flush_cycles();
            return (self.cycles - start) as u32;
        }
        if self.stopped {
            self.cycles += 4;
            return 4;
        }
        let tracing = self.sr & SR_T != 0;
        self.execute_one(bus);
        if tracing && !self.halted {
            self.trace_pending = true;
        }
        self.flush_cycles();
        (self.cycles - start) as u32
    }

    /// Run until `self.cycles >= until` or the bus deadline. Interrupts are
    /// checked between instructions.
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn run<B: Bus>(&mut self, bus: &mut B, until: u64) {
        self.flush_cycles();
        let base = self.cycles;
        let max_span = until.saturating_sub(base).min(0x4000_0000) as u32;
        if max_span == 0 {
            return;
        }
        bus.start_slice(base, max_span);
        if self.idle.watching {
            // Devices may have changed memory since the last slice.
            self.idle_restart();
        }
        loop {
            let lim = if B::LIMIT_WITHIN_SLICE { bus.slice_limit() } else { max_span.min(bus.slice_limit()) };
            if self.slice_cycles >= lim {
                break;
            }
            // Collapse all rare control checks into one word load + branch.
            // (With the T bit set, `irq_dirty` or `trace_pending` is, too.)
            if self.ctrl_word() != 0 {
                if self.halted {
                    self.slice_cycles = lim;
                    break;
                }
                if self.irq_dirty || self.trace_pending {
                    self.irq_dirty = false;
                    if self.trace_pending {
                        self.trace_pending = false;
                        self.exception(bus, vector::TRACE, self.pc, 34);
                        self.irq_dirty = true;
                        continue;
                    }
                    if self.interrupt_pending() {
                        self.service_interrupt(bus);
                        self.irq_dirty = true;
                        continue;
                    }
                    if self.idle.watching {
                        self.idle_step(bus, lim);
                    }
                }
                if self.stopped {
                    // Nothing will happen until an interrupt arrives.
                    self.slice_cycles = lim;
                    break;
                }
                if self.sr & SR_T != 0 {
                    self.trace_pending = true;
                }
            }
            let pc = self.pc;
            self.instr_pc = pc;
            if cfg!(feature = "ae-timing") {
                self.instr_start = base + self.slice_cycles as u64;
                self.acc = 0;
            }
            let op = match self.fetch16(bus) {
                Ok(op) => op,
                Err(_) => {
                    self.group0_exception(bus);
                    continue;
                }
            };
            if self.exec(bus, op).is_err() {
                if !self.fault.ir_override {
                    self.ir = op as u16;
                }
                self.group0_exception(bus);
            }
        }
        self.flush_cycles();
    }

    /// Decode and execute exactly one instruction (no interrupt or trace
    /// processing). Used by the single-step tests.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn execute_one<B: Bus>(&mut self, bus: &mut B) {
        self.instr_pc = self.pc;
        if cfg!(feature = "ae-timing") {
            self.instr_start = self.cycles + self.slice_cycles as u64;
        }
        let r = match self.fetch16(bus) {
            Ok(op) => {
                self.ir = op as u16;
                if cfg!(feature = "ae-timing") {
                    self.acc = 0;
                }
                self.exec(bus, op as u32)
            }
            Err(a) => Err(a),
        };
        if r.is_err() {
            self.group0_exception(bus);
        }
        self.flush_cycles();
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn service_interrupt<B: Bus>(&mut self, bus: &mut B) {
        let level = self.ipl;
        if level == 7 {
            self.nmi_latch = false;
        }
        self.stopped = false;
        let old_sr = self.sr;
        let vec = match bus.int_ack(level) {
            IntAck::Vector(v) => v,
            IntAck::Autovector => vector::AUTOVECTOR_BASE + level,
            IntAck::Spurious => vector::SPURIOUS,
        };
        self.set_sr((old_sr | SR_S) & !SR_T);
        self.sr = (self.sr & !0x0700) | ((level as u16) << 8);
        self.irq_dirty = true;
        self.add_cycles(44);
        let pc = self.pc;
        if self.push_frame(bus, pc, old_sr).is_err() {
            self.double_fault();
            return;
        }
        self.jump_vector(bus, vec);
    }

    // ---------------------------------------------------------------
    // Exceptions
    // ---------------------------------------------------------------

    /// Group 1/2 exception: push PC and SR, jump through the vector.
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub(crate) fn exception<B: Bus>(&mut self, bus: &mut B, vec: u8, pc: u32, cycles: u32) {
        let old_sr = self.sr;
        self.set_sr((old_sr | SR_S) & !SR_T);
        self.trace_pending = false;
        self.add_cycles(cycles);
        if self.push_frame(bus, pc, old_sr).is_err() {
            self.double_fault();
            return;
        }
        self.jump_vector(bus, vec);
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn push_frame<B: Bus>(&mut self, bus: &mut B, pc: u32, sr: u16) -> R<()> {
        let sp = self.a[7].wrapping_sub(6);
        self.a[7] = sp;
        // The 68000 writes PC low, SR, then PC high.
        self.write16(bus, sp.wrapping_add(4), pc as u16)?;
        self.write16(bus, sp, sr)?;
        self.write16(bus, sp.wrapping_add(2), (pc >> 16) as u16)?;
        Ok(())
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn jump_vector<B: Bus>(&mut self, bus: &mut B, vec: u8) {
        let addr = (vec as u32) * 4;
        match Self::raw_read_long(bus, addr) {
            Ok(target) => {
                self.pc = target;
                if target & 1 != 0 {
                    // Address error on the first prefetch of the handler.
                    self.fault = Fault {
                        addr: target,
                        pc: target,
                        read: true,
                        instr: true,
                        fc: 6,
                        address_error: true,
                        ir_override: false,
                    };
                    self.group0_exception(bus);
                }
            }
            Err(_) => self.double_fault(),
        }
    }

    fn double_fault(&mut self) {
        self.halted = true;
    }

    /// Bus error / address error processing using `self.fault`.
    #[cold]
    #[inline(never)]
    pub(crate) fn group0_exception<B: Bus>(&mut self, bus: &mut B) {
        let f = self.fault;
        let vec = if f.address_error { vector::ADDRESS_ERROR } else { vector::BUS_ERROR };
        let old_sr = self.sr;
        self.set_sr((old_sr | SR_S) & !SR_T);
        self.trace_pending = false;
        if cfg!(feature = "ae-timing") {
            // Cycles up to the faulting access, the aborted access and the
            // exception sequence.
            self.cycles = self.instr_start + self.acc as u64 + 58;
            self.slice_cycles = 0;
        } else {
            self.add_cycles(50);
        }
        // Status word: bit4 R/W (1 = read), FC in bits 2-0. The upper bits
        // carry IR (as MAME's microcoded core and SingleStepTests show), and
        // the I/N bit reads as 0.
        let status: u16 = (self.ir & 0xFFE0) | if f.read { 0x10 } else { 0 } | (f.fc as u16 & 7);
        let pc = f.pc;
        let sp = self.a[7].wrapping_sub(14);
        self.a[7] = sp;
        let r: R<()> = (|| {
            self.write16(bus, sp.wrapping_add(12), pc as u16)?;
            self.write16(bus, sp.wrapping_add(8), old_sr)?;
            self.write16(bus, sp.wrapping_add(10), (pc >> 16) as u16)?;
            self.write16(bus, sp.wrapping_add(6), self.ir)?;
            self.write16(bus, sp.wrapping_add(4), f.addr as u16)?;
            self.write16(bus, sp, status)?;
            self.write16(bus, sp.wrapping_add(2), (f.addr >> 16) as u16)?;
            Ok(())
        })();
        if r.is_err() {
            self.double_fault();
            return;
        }
        self.jump_vector(bus, vec);
    }

    // ---------------------------------------------------------------
    // Memory access helpers (with fault recording)
    // ---------------------------------------------------------------

    #[inline(always)]
    pub(crate) fn data_fc(&self) -> u8 {
        if self.supervisor() {
            5
        } else {
            1
        }
    }
    #[inline(always)]
    pub(crate) fn prog_fc(&self) -> u8 {
        if self.supervisor() {
            6
        } else {
            2
        }
    }

    /// `ea::mode_index` of the last effective address.
    fn ea_index(&self) -> u32 {
        ea::mode_index((self.ea_info >> 3) & 7, self.ea_info & 7)
    }
    fn ea_long(&self) -> bool {
        self.ea_info >> 8 == Size::Long as u32
    }

    /// The PC the 68000 stacks for a group 0 fault on a data access. The
    /// value depends on how far the prefetch has got when the access is
    /// made; the offsets below were derived from SingleStepTests/m68000.
    fn data_fault_pc(&self, read: bool) -> u32 {
        let idx = if self.ea_info & ea::EA_PLUS2 != 0 { 13 } else { self.ea_index() };
        let adj: i32 = match idx {
            13 => 2,
            // d16(An), d8(An,Xn), d16(PC), d8(PC,Xn)
            5 | 6 | 9 | 10 => {
                if read {
                    -2
                } else {
                    0
                }
            }
            // (An), (An)+
            2 | 3 => {
                if read {
                    0
                } else {
                    2
                }
            }
            // -(An)
            4 => {
                if read {
                    if self.ea_long() {
                        0
                    } else {
                        2
                    }
                } else if self.ea_long() {
                    2
                } else {
                    0
                }
            }
            // abs.L
            8 => {
                if read {
                    0
                } else {
                    -2
                }
            }
            _ => 0,
        };
        self.pc.wrapping_add(adj as u32)
    }

    #[cold]
    fn record_fault(&mut self, addr: u32, read: bool, instr: bool, address_error: bool) -> Abort {
        // PC-relative operands are read from program space.
        let prog = instr || matches!(self.ea_index(), 9 | 10);
        let fc = if prog { self.prog_fc() } else { self.data_fc() };
        let pc = if instr { self.pc } else { self.data_fault_pc(read) };
        if !instr && self.ea_long() && self.ea_index() == 3 && self.ea_info & ea::EA_PLUS2 == 0 {
            // A faulting long (An)+ access leaves An unchanged.
            let r = (self.ea_info & 7) as usize;
            self.a[r] = self.a[r].wrapping_sub(4);
        }
        self.fault = Fault { addr, pc, read, instr, fc, address_error, ir_override: false };
        Abort
    }

    #[cold]
    pub(crate) fn addr_fault(&mut self, addr: u32, read: bool, instr: bool) -> Abort {
        self.record_fault(addr, read, instr, true)
    }

    #[cold]
    pub(crate) fn bus_fault(&mut self, addr: u32, read: bool, instr: bool) -> Abort {
        self.record_fault(addr, read, instr, false)
    }

    /// Account cycles inside an instruction (ae-timing feature only).
    #[inline(always)]
    pub(crate) fn tick(&mut self, n: u32) {
        if cfg!(feature = "ae-timing") {
            self.acc += n;
        }
    }

    // Each access has a short inline part for main memory and one
    // out-of-line part for everything else (devices, odd addresses, bits
    // set in the unused upper byte), which keeps the instruction handlers
    // small.

    #[inline(always)]
    pub(crate) fn fetch16<B: Bus>(&mut self, bus: &mut B) -> R<u32> {
        let pc = self.pc;
        if pc & WORD_CHECK == 0 {
            if let Some(v) = bus.try_read_word_fast(pc) {
                self.pc = pc.wrapping_add(2);
                self.tick(4);
                return Ok(v as u32);
            }
        }
        self.fetch16_slow(bus, pc)
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn fetch16_slow<B: Bus>(&mut self, bus: &mut B, pc: u32) -> R<u32> {
        if pc & 1 != 0 {
            return Err(self.addr_fault(pc, true, true));
        }
        match bus.read_word_at(pc & 0xFF_FFFF, self.slice_cycles) {
            Ok(v) => {
                self.pc = pc.wrapping_add(2);
                self.tick(4);
                Ok(v as u32)
            }
            Err(_) => Err(self.bus_fault(pc, true, true)),
        }
    }

    #[inline(always)]
    pub(crate) fn fetch32<B: Bus>(&mut self, bus: &mut B) -> R<u32> {
        let hi = self.fetch16(bus)?;
        let lo = self.fetch16(bus)?;
        Ok((hi << 16) | lo)
    }

    #[inline(always)]
    pub(crate) fn read8<B: Bus>(&mut self, bus: &mut B, addr: u32) -> R<u32> {
        if let Some(v) = bus.try_read_byte_fast(addr & 0xFF_FFFF) {
            self.tick(4);
            return Ok(v as u32);
        }
        self.read8_slow(bus, addr)
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn read8_slow<B: Bus>(&mut self, bus: &mut B, addr: u32) -> R<u32> {
        match bus.read_byte_at(addr & 0xFF_FFFF, self.slice_cycles) {
            Ok(v) => {
                self.tick(4);
                Ok(v as u32)
            }
            Err(_) => Err(self.bus_fault(addr, true, false)),
        }
    }

    #[inline(always)]
    pub(crate) fn read16<B: Bus>(&mut self, bus: &mut B, addr: u32) -> R<u32> {
        if addr & WORD_CHECK == 0 {
            if let Some(v) = bus.try_read_word_fast(addr) {
                self.tick(4);
                return Ok(v as u32);
            }
        }
        self.read16_slow(bus, addr)
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn read16_slow<B: Bus>(&mut self, bus: &mut B, addr: u32) -> R<u32> {
        if addr & 1 != 0 {
            return Err(self.addr_fault(addr, true, false));
        }
        match bus.read_word_at(addr & 0xFF_FFFF, self.slice_cycles) {
            Ok(v) => {
                self.tick(4);
                Ok(v as u32)
            }
            Err(_) => Err(self.bus_fault(addr, true, false)),
        }
    }

    #[inline(always)]
    pub(crate) fn read32<B: Bus>(&mut self, bus: &mut B, addr: u32) -> R<u32> {
        if addr & WORD_CHECK == 0 {
            if let Some(v) = bus.try_read_long_fast(addr) {
                self.tick(8);
                return Ok(v);
            }
        }
        self.read32_slow(bus, addr)
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn read32_slow<B: Bus>(&mut self, bus: &mut B, addr: u32) -> R<u32> {
        let hi = self.read16_slow(bus, addr)?;
        let lo = self.read16_slow(bus, addr.wrapping_add(2))?;
        Ok((hi << 16) | lo)
    }

    #[inline(always)]
    pub(crate) fn write8<B: Bus>(&mut self, bus: &mut B, addr: u32, v: u8) -> R<()> {
        if bus.try_write_byte_fast(addr & 0xFF_FFFF, v) {
            self.tick(4);
            return Ok(());
        }
        self.write8_slow(bus, addr, v)
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn write8_slow<B: Bus>(&mut self, bus: &mut B, addr: u32, v: u8) -> R<()> {
        match bus.write_byte_at(addr & 0xFF_FFFF, v, self.slice_cycles) {
            Ok(()) => {
                self.tick(4);
                Ok(())
            }
            Err(_) => Err(self.bus_fault(addr, false, false)),
        }
    }

    #[inline(always)]
    pub(crate) fn write16<B: Bus>(&mut self, bus: &mut B, addr: u32, v: u16) -> R<()> {
        if addr & WORD_CHECK == 0 && bus.try_write_word_fast(addr, v) {
            self.tick(4);
            return Ok(());
        }
        self.write16_slow(bus, addr, v)
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn write16_slow<B: Bus>(&mut self, bus: &mut B, addr: u32, v: u16) -> R<()> {
        if addr & 1 != 0 {
            return Err(self.addr_fault(addr, false, false));
        }
        match bus.write_word_at(addr & 0xFF_FFFF, v, self.slice_cycles) {
            Ok(()) => {
                self.tick(4);
                Ok(())
            }
            Err(_) => Err(self.bus_fault(addr, false, false)),
        }
    }

    #[inline(always)]
    pub(crate) fn write32<B: Bus>(&mut self, bus: &mut B, addr: u32, v: u32) -> R<()> {
        if addr & WORD_CHECK == 0 && bus.try_write_long_fast(addr, v) {
            self.tick(8);
            return Ok(());
        }
        self.write32_slow(bus, addr, v)
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn write32_slow<B: Bus>(&mut self, bus: &mut B, addr: u32, v: u32) -> R<()> {
        if addr & 1 == 0 && bus.try_write_long_io(addr & 0xFF_FFFF, v) {
            self.tick(8);
            return Ok(());
        }
        self.write16_slow(bus, addr, (v >> 16) as u16)?;
        self.write16_slow(bus, addr.wrapping_add(2), v as u16)
    }

    /// Long write for `-(An)`: if done word by word, the low word is first.
    #[inline(always)]
    pub(crate) fn write32_low_first<B: Bus>(&mut self, bus: &mut B, addr: u32, v: u32) -> R<()> {
        if addr & WORD_CHECK == 0 && bus.try_write_long_fast(addr, v) {
            self.tick(8);
            return Ok(());
        }
        self.write32_low_first_slow(bus, addr, v)
    }

    #[cold]
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn write32_low_first_slow<B: Bus>(&mut self, bus: &mut B, addr: u32, v: u32) -> R<()> {
        if addr & 1 == 0 && bus.try_write_long_io(addr & 0xFF_FFFF, v) {
            self.tick(8);
            return Ok(());
        }
        self.write16_slow(bus, addr.wrapping_add(2), v as u16)?;
        self.write16_slow(bus, addr, (v >> 16) as u16)
    }

    #[inline(always)]
    pub(crate) fn push32<B: Bus>(&mut self, bus: &mut B, v: u32) -> R<()> {
        let sp = self.a[7].wrapping_sub(4);
        self.write32(bus, sp, v)?;
        self.a[7] = sp;
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn pop32<B: Bus>(&mut self, bus: &mut B) -> R<u32> {
        let sp = self.a[7];
        let v = self.read32(bus, sp)?;
        self.a[7] = sp.wrapping_add(4);
        Ok(v)
    }
}

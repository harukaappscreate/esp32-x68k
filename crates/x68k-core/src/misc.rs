//! Small devices: video controller, system port, PPI, SCC, IOC, sprite
//! controller registers.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::vec;
use alloc::vec::Vec;

/// Video controller ($E82000): palettes and the three control registers.
pub struct VideoCtrl {
    /// 256 graphic palette words followed by 256 text/sprite palette words.
    pub palette: Vec<u16>,
    pub r0: u16,
    pub r1: u16,
    pub r2: u16,
}

impl VideoCtrl {
    pub fn new() -> Self {
        VideoCtrl { palette: vec![0; 512], r0: 0, r1: 0, r2: 0 }
    }
    pub fn read_word(&self, off: u32) -> u16 {
        match off {
            0x000..=0x3FF => self.palette[(off >> 1) as usize],
            0x400..=0x4FF => self.r0,
            0x500..=0x5FF => self.r1,
            0x600..=0x6FF => self.r2,
            _ => 0,
        }
    }
    pub fn write_word(&mut self, off: u32, v: u16, mask: u16) {
        let m = |x: &mut u16| *x = (*x & !mask) | (v & mask);
        match off {
            0x000..=0x3FF => m(&mut self.palette[(off >> 1) as usize]),
            0x400..=0x4FF => m(&mut self.r0),
            0x500..=0x5FF => m(&mut self.r1),
            0x600..=0x6FF => m(&mut self.r2),
            _ => {}
        }
    }
}

/// System port ($E8E001..$E8E00F).
pub struct SysPort {
    pub contrast: u8,
    pub tv: u8,
    pub image_unit: u8,
    pub keyctrl: u8,
    pub sram_write: bool,
    pub power_off_seq: u8,
    pub power_off: bool,
}

impl SysPort {
    pub fn new() -> Self {
        SysPort {
            contrast: 0x0F,
            tv: 0,
            image_unit: 0,
            keyctrl: 0,
            sram_write: false,
            power_off_seq: 0,
            power_off: false,
        }
    }
    pub fn read(&self, reg: u32) -> u8 {
        match reg {
            0 => 0xF0 | self.contrast,
            1 => 0xF0 | (self.tv & 0x0F),
            3 => 0xF0 | self.keyctrl,
            // MPU clock / type: 10 MHz 68000.
            5 => 0xFF,
            _ => 0xFF,
        }
    }
    pub fn write(&mut self, reg: u32, v: u8) {
        match reg {
            0 => self.contrast = v & 0x0F,
            1 => self.tv = v,
            2 => self.image_unit = v,
            3 => self.keyctrl = v & 0x0F,
            6 => self.sram_write = v == 0x31,
            7 => {
                self.power_off_seq = match (self.power_off_seq, v) {
                    (_, 0x00) => 1,
                    (1, 0x0F) => 2,
                    (2, 0x0F) => {
                        self.power_off = true;
                        0
                    }
                    _ => 0,
                };
            }
            _ => {}
        }
    }
}

/// i8255 PPI ($E9A001..$E9A007): joysticks and ADPCM rate/pan.
pub struct Ppi {
    pub port_c: u8,
    pub ctrl: u8,
    /// Joystick inputs (active low bits), set by the host.
    pub joy: [u8; 2],
}

/// Joystick bits as passed to [`Ppi::set_joy`] (1 = pressed).
pub const JOY_UP: u8 = 0x01;
pub const JOY_DOWN: u8 = 0x02;
pub const JOY_LEFT: u8 = 0x04;
pub const JOY_RIGHT: u8 = 0x08;
pub const JOY_A: u8 = 0x20;
pub const JOY_B: u8 = 0x40;
const JOY_MASK: u8 = JOY_UP | JOY_DOWN | JOY_LEFT | JOY_RIGHT | JOY_A | JOY_B;

impl Ppi {
    pub fn new() -> Self {
        Ppi { port_c: 0x0B, ctrl: 0x92, joy: [0xFF, 0xFF] }
    }
    /// Set the state of joystick `port` (0 or 1); `pressed` uses the
    /// `JOY_*` bits. The port reads active low, unused bits as 1.
    pub fn set_joy(&mut self, port: usize, pressed: u8) {
        self.joy[port & 1] = !(pressed & JOY_MASK);
    }
    pub fn read(&self, reg: u32) -> u8 {
        match reg {
            0 => self.joy[0],
            1 => self.joy[1],
            2 => self.port_c,
            _ => 0xFF,
        }
    }
    pub fn write(&mut self, reg: u32, v: u8) {
        match reg {
            2 => self.port_c = v,
            3 => {
                if v & 0x80 != 0 {
                    self.ctrl = v;
                } else {
                    let bit = (v >> 1) & 7;
                    if v & 1 != 0 {
                        self.port_c |= 1 << bit;
                    } else {
                        self.port_c &= !(1 << bit);
                    }
                }
            }
            _ => {}
        }
    }
    /// ADPCM sample rate select (port C bits 2-3).
    pub fn adpcm_rate(&self) -> u8 {
        (self.port_c >> 2) & 3
    }
    /// ADPCM output enables (port C bit0 = right off, bit1 = left off).
    pub fn adpcm_pan(&self) -> u8 {
        self.port_c & 3
    }
}

/// Z8530 SCC ($E98001..$E98007). Channel B = mouse, channel A = RS-232C.
/// Stage 1: register file, transmit always ready, nothing received.
pub struct Scc {
    ptr: [u8; 2],
    wr: [[u8; 16]; 2],
    /// Bytes sent on channel A (RS-232C), for the host to pick up.
    pub tx_a: Vec<u8>,
}

impl Scc {
    pub fn new() -> Self {
        Scc { ptr: [0; 2], wr: [[0; 16]; 2], tx_a: Vec::new() }
    }
    /// reg: 0 = B command, 1 = B data, 2 = A command, 3 = A data.
    pub fn read(&mut self, reg: u32) -> u8 {
        let ch = if reg >= 2 { 0 } else { 1 };
        match reg & 1 {
            0 => {
                let p = self.ptr[ch];
                self.ptr[ch] = 0;
                match p {
                    0 => 0x04 | 0x20 | 0x08, // TX empty, CTS, DCD
                    1 => 0x01,               // all sent
                    2 => {
                        if ch == 1 {
                            // Channel B returns the status-modified vector.
                            self.wr[0][2] | 0x06
                        } else {
                            self.wr[0][2]
                        }
                    }
                    3 => 0,
                    _ => 0,
                }
            }
            _ => 0,
        }
    }
    pub fn write(&mut self, reg: u32, v: u8) {
        let ch = if reg >= 2 { 0 } else { 1 };
        match reg & 1 {
            0 => {
                let p = self.ptr[ch];
                if p == 0 {
                    self.ptr[ch] = v & 7;
                    if (v >> 3) & 7 == 1 {
                        self.ptr[ch] |= 8;
                    }
                    self.wr[ch][0] = v;
                } else {
                    // WR2 and WR9 are shared.
                    match p {
                        2 | 9 => {
                            self.wr[0][p as usize] = v;
                            self.wr[1][p as usize] = v;
                        }
                        _ => self.wr[ch][p as usize] = v,
                    }
                    self.ptr[ch] = 0;
                }
            }
            _ => {
                if ch == 0 && self.tx_a.len() < 4096 {
                    self.tx_a.push(v);
                }
            }
        }
    }
}

/// I/O controller ($E9C001/$E9C003): level-1 interrupts of FDC, FDD,
/// SASI and printer.
#[derive(Clone)]
pub struct Ioc {
    pub enable: u8,
    pub vector: u8,
    pub fdc_int: bool,
    pub fdd_int: bool,
    pub hdd_int: bool,
}

impl Ioc {
    pub fn new() -> Self {
        Ioc { enable: 0, vector: 0, fdc_int: false, fdd_int: false, hdd_int: false }
    }
    pub fn read(&self, reg: u32) -> u8 {
        match reg {
            0 => {
                let mut v = self.enable & 0x0F;
                if self.fdc_int {
                    v |= 0x80;
                }
                if self.fdd_int {
                    v |= 0x40;
                }
                if self.hdd_int {
                    v |= 0x10;
                }
                v
            }
            _ => 0xFF,
        }
    }
    pub fn write(&mut self, reg: u32, v: u8) {
        match reg {
            0 => self.enable = v & 0x0F,
            1 => self.vector = v & 0xFC,
            _ => {}
        }
    }
    /// Interrupt request: (FDC, FDD, HDD) gated by the enables.
    pub fn irq(&self) -> bool {
        (self.fdc_int && self.enable & 0x04 != 0)
            || (self.fdd_int && self.enable & 0x02 != 0)
            || (self.hdd_int && self.enable & 0x08 != 0)
    }
    pub fn ack(&mut self) -> Option<u8> {
        if self.fdc_int && self.enable & 0x04 != 0 {
            return Some(self.vector);
        }
        if self.fdd_int && self.enable & 0x02 != 0 {
            self.fdd_int = false;
            return Some(self.vector | 1);
        }
        if self.hdd_int && self.enable & 0x08 != 0 {
            return Some(self.vector | 2);
        }
        None
    }
}

/// CYNTHIA sprite/BG controller ($EB0000..$EBFFFF): registers and pattern
/// memory. `render` does the drawing.
pub struct Sprite {
    /// $EB0000-$EB07FF: 128 sprites x 4 words (mirrored).
    pub regs: Vec<u16>,
    /// $EB0800-$EB0811: BG scroll, control, timing.
    pub ctrl: [u16; 9],
    /// $EB8000-$EBFFFF: PCG and BG name tables.
    pub pcg: Vec<u8>,
    /// Which blocks of 256 bytes of `pcg` have been written to (1), as
    /// `bus::Written`.
    pub pcg_written: [u8; 128],
}

impl Sprite {
    pub fn new() -> Self {
        Sprite { regs: vec![0; 0x400], ctrl: [0; 9], pcg: vec![0; 0x8000], pcg_written: [1; 128] }
    }
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn read_word(&self, off: u32) -> u16 {
        match off {
            0x0000..=0x07FF => self.regs[((off & 0x3FF) >> 1) as usize],
            0x0800..=0x0811 => self.ctrl[((off - 0x800) >> 1) as usize],
            0x8000..=0xFFFF => {
                let a = (off - 0x8000) as usize;
                ((self.pcg[a] as u16) << 8) | self.pcg[a + 1] as u16
            }
            _ => 0,
        }
    }
    /// Two registers at once ($EB0000-$EB07FF); `false` if the pair wraps.
    #[inline(always)]
    pub fn write_reg_pair(&mut self, off: u32, hi: u16, lo: u16) -> bool {
        let i = ((off & 0x3FF) >> 1) as usize;
        match self.regs.get_mut(i..i + 2) {
            Some(r) if i < 0x1FF => {
                r[0] = hi;
                r[1] = lo;
                true
            }
            _ => false,
        }
    }
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn write_word(&mut self, off: u32, v: u16, mask: u16) {
        let m = |x: &mut u16| *x = (*x & !mask) | (v & mask);
        match off {
            0x0000..=0x07FF => m(&mut self.regs[((off & 0x3FF) >> 1) as usize]),
            0x0800..=0x0811 => m(&mut self.ctrl[((off - 0x800) >> 1) as usize]),
            0x8000..=0xFFFF => {
                let a = (off - 0x8000) as usize;
                self.pcg_written[(a >> 8) & 127] = 1;
                if mask & 0xFF00 != 0 {
                    self.pcg[a] = (v >> 8) as u8;
                }
                if mask & 0x00FF != 0 {
                    self.pcg[a + 1] = v as u8;
                }
            }
            _ => {}
        }
    }
}

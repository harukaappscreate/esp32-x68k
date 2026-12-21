//! HD63450 DMAC registers. The transfers themselves are carried out by the
//! bus (it owns the memory); this module keeps the channel state.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! X68000 channels: 0 = FDC, 1 = SASI, 2 = user (memory to memory),
//! 3 = ADPCM. Interrupt level 3, vectors from NIVR/EIVR.

#[derive(Clone, Copy, Default)]
pub struct Channel {
    pub csr: u8,
    pub cer: u8,
    pub dcr: u8,
    pub ocr: u8,
    pub scr: u8,
    pub ccr: u8,
    pub mtc: u16,
    pub mar: u32,
    pub dar: u32,
    pub btc: u16,
    pub bar: u32,
    pub nivr: u8,
    pub eivr: u8,
    pub mfc: u8,
    pub cpr: u8,
    pub dfc: u8,
    pub bfc: u8,
}

pub const CSR_COC: u8 = 0x80;
pub const CSR_BTC: u8 = 0x40;
pub const CSR_NDT: u8 = 0x20;
pub const CSR_ERR: u8 = 0x10;
pub const CSR_ACT: u8 = 0x08;

pub const CCR_STR: u8 = 0x80;
pub const CCR_CNT: u8 = 0x40;
pub const CCR_HLT: u8 = 0x20;
pub const CCR_SAB: u8 = 0x10;
pub const CCR_INT: u8 = 0x08;

impl Channel {
    /// Device to memory?
    pub fn dev_to_mem(&self) -> bool {
        self.ocr & 0x80 != 0
    }
    /// Operand size in bytes (OCR SIZE: 00 byte, 01 word, 10 long, 11 unpacked byte).
    pub fn size(&self) -> u32 {
        match (self.ocr >> 4) & 3 {
            1 => 2,
            2 => 4,
            _ => 1,
        }
    }
    /// Chaining mode: 0 none, 2 array, 3 linked array.
    pub fn chain(&self) -> u8 {
        (self.ocr >> 2) & 3
    }
    /// Request generation: 0 auto limited, 1 auto max, 2 external, 3 auto first/external.
    pub fn reqg(&self) -> u8 {
        self.ocr & 3
    }
    pub fn mem_step(&self) -> i32 {
        match (self.scr >> 2) & 3 {
            1 => 1,
            2 => -1,
            _ => 0,
        }
    }
    pub fn dev_step(&self) -> i32 {
        match self.scr & 3 {
            1 => 1,
            2 => -1,
            _ => 0,
        }
    }
    pub fn active(&self) -> bool {
        self.csr & CSR_ACT != 0
    }
}

pub struct Dmac {
    pub ch: [Channel; 4],
    pub gcr: u8,
    pub irq_changed: bool,
}

/// What the bus must do after a register write.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DmacAction {
    None,
    /// Channel was started.
    Start(usize),
}

impl Dmac {
    pub fn new() -> Self {
        Dmac { ch: [Channel::default(); 4], gcr: 0, irq_changed: true }
    }

    pub fn reset(&mut self) {
        *self = Dmac::new();
    }

    pub fn irq(&self) -> bool {
        self.ch.iter().any(|c| c.ccr & CCR_INT != 0 && c.csr & (CSR_COC | CSR_ERR | CSR_BTC) != 0)
    }

    /// Vector for the highest priority interrupting channel.
    pub fn ack(&mut self) -> Option<u8> {
        for c in self.ch.iter() {
            if c.ccr & CCR_INT != 0 && c.csr & (CSR_COC | CSR_ERR | CSR_BTC) != 0 {
                return Some(if c.csr & CSR_ERR != 0 { c.eivr } else { c.nivr });
            }
        }
        None
    }

    /// Mark a channel's operation complete.
    pub fn complete(&mut self, i: usize, ok: bool, err_code: u8) {
        let c = &mut self.ch[i];
        c.csr &= !CSR_ACT;
        c.csr |= CSR_COC;
        if !ok {
            c.csr |= CSR_ERR;
            c.cer = err_code;
        }
        c.ccr &= !(CCR_STR | CCR_CNT);
        self.irq_changed = true;
    }

    pub fn read_byte(&self, offset: u32) -> u8 {
        let i = ((offset >> 6) & 3) as usize;
        let r = offset & 0x3F;
        let c = &self.ch[i];
        if offset == 0xFF {
            return self.gcr;
        }
        match r {
            0x00 => c.csr,
            0x01 => c.cer,
            0x04 => c.dcr,
            0x05 => c.ocr,
            0x06 => c.scr,
            0x07 => c.ccr,
            0x0A => (c.mtc >> 8) as u8,
            0x0B => c.mtc as u8,
            0x0C..=0x0F => (c.mar >> (8 * (3 - (r - 0x0C)))) as u8,
            0x14..=0x17 => (c.dar >> (8 * (3 - (r - 0x14)))) as u8,
            0x1A => (c.btc >> 8) as u8,
            0x1B => c.btc as u8,
            0x1C..=0x1F => (c.bar >> (8 * (3 - (r - 0x1C)))) as u8,
            0x25 => c.nivr,
            0x27 => c.eivr,
            0x29 => c.mfc,
            0x2D => c.cpr,
            0x31 => c.dfc,
            0x39 => c.bfc,
            _ => 0,
        }
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn write_byte(&mut self, offset: u32, v: u8) -> DmacAction {
        if offset == 0xFF {
            self.gcr = v;
            return DmacAction::None;
        }
        let i = ((offset >> 6) & 3) as usize;
        let r = offset & 0x3F;
        let c = &mut self.ch[i];
        let set_byte = |x: u32, idx: u32, v: u8| -> u32 {
            let sh = 8 * (3 - idx);
            (x & !(0xFF << sh)) | ((v as u32) << sh)
        };
        match r {
            0x00 => {
                // Writing 1 clears COC/BTC/NDT/ERR (and the PCS edge bit).
                let clr = v & (CSR_COC | CSR_BTC | CSR_NDT | CSR_ERR | 0x02);
                c.csr &= !clr;
                if clr & CSR_ERR != 0 {
                    c.cer = 0;
                }
                self.irq_changed = true;
            }
            0x04 => c.dcr = v,
            0x05 => c.ocr = v,
            0x06 => c.scr = v,
            0x07 => {
                if v & CCR_SAB != 0 {
                    // Software abort.
                    if c.active() {
                        c.csr &= !CSR_ACT;
                        c.csr |= CSR_COC | CSR_ERR;
                        c.cer = 0x11;
                    }
                    c.ccr = v & CCR_INT;
                    self.irq_changed = true;
                    return DmacAction::None;
                }
                let start = v & CCR_STR != 0 && !c.active();
                c.ccr = (c.ccr & CCR_STR) | v;
                if v & CCR_HLT == 0 && c.ccr & CCR_HLT != 0 {
                    c.ccr &= !CCR_HLT;
                }
                self.irq_changed = true;
                if start {
                    if c.csr & (CSR_COC | CSR_BTC | CSR_NDT | CSR_ERR) != 0 {
                        // The channel must be cleared before starting.
                        c.csr |= CSR_ERR;
                        c.cer = 0x02;
                        c.ccr &= !CCR_STR;
                        return DmacAction::None;
                    }
                    c.csr |= CSR_ACT;
                    return DmacAction::Start(i);
                }
            }
            0x0A => c.mtc = (c.mtc & 0x00FF) | ((v as u16) << 8),
            0x0B => c.mtc = (c.mtc & 0xFF00) | v as u16,
            0x0C..=0x0F => c.mar = set_byte(c.mar, r - 0x0C, v),
            0x14..=0x17 => c.dar = set_byte(c.dar, r - 0x14, v),
            0x1A => c.btc = (c.btc & 0x00FF) | ((v as u16) << 8),
            0x1B => c.btc = (c.btc & 0xFF00) | v as u16,
            0x1C..=0x1F => c.bar = set_byte(c.bar, r - 0x1C, v),
            0x25 => c.nivr = v,
            0x27 => c.eivr = v,
            0x29 => c.mfc = v,
            0x2D => c.cpr = v,
            0x31 => c.dfc = v,
            0x39 => c.bfc = v,
            _ => {}
        }
        DmacAction::None
    }
}

impl Default for Dmac {
    fn default() -> Self {
        Self::new()
    }
}

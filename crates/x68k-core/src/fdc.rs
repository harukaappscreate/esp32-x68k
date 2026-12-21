//! uPD72065 floppy disk controller and the X68000 drive control port.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Registers ($E94001..$E94007, odd addresses):
//! - $E94001 R: main status register
//! - $E94003 R/W: data register
//! - $E94005 R: status of the drives selected by the last write (bit7 =
//!   disk inserted); W: drive option (bits 0-3 drive mask, bit5 eject,
//!   bit6 eject inhibit, bit7 LED blink)
//! - $E94007 W: access drive select (bit7 motor, bit4 2DD, bits 0-1 drive)
//!
//! Data moves by DMA (DMAC channel 0). Command execution is completed by an
//! event a short time after the command bytes are received.

use crate::disk::Floppy;
use alloc::vec;
use alloc::vec::Vec;

/// Result of handing a byte to / taking a byte from the DMAC.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dma {
    Ok,
    /// Transfer count exhausted (terminal count).
    Tc,
    /// Channel not active or error.
    Stop,
}

pub trait DmaPort {
    fn put(&mut self, b: u8) -> Dma;
    fn get(&mut self) -> (u8, Dma);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Command,
    Exec,
    Result,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Exec {
    None,
    Read { deleted: bool },
    Write { deleted: bool },
    ReadId,
    Format,
    Seek { drive: usize, cyl: u8 },
    Recalibrate { drive: usize },
}

pub struct Drive {
    pub disk: Option<Floppy>,
    pub cyl: u8,
    pub eject_inhibit: bool,
    pub led_blink: bool,
}

pub struct Fdc {
    pub drives: [Drive; 4],
    option_sel: u8,
    access: u8,
    phase: Phase,
    cmd: [u8; 9],
    cmd_len: usize,
    cmd_pos: usize,
    result: [u8; 7],
    res_len: usize,
    res_pos: usize,
    exec: Exec,
    exec_at: u64,
    /// Pending Sense Interrupt Status results (ST0, PCN).
    sense: Vec<(u8, u8)>,
    seeking: u8,
    pub int: bool,
    /// Media change since the IOC last looked (FDD interrupt).
    pub media_changed: bool,
    pub irq_changed: bool,
    srt_hut: u8,
    hlt_nd: u8,
    /// Debug counters.
    pub sectors_read: u64,
    pub sectors_written: u64,
}

/// Command lengths indexed by the low 5 bits of the command byte.
fn command_len(op: u8) -> usize {
    match op & 0x1F {
        0x02 => 9, // read diagnostic (read track)
        0x03 => 3, // specify
        0x04 => 2, // sense drive status
        0x05 | 0x09 => 9,
        0x06 | 0x0C => 9,
        0x07 => 2,               // recalibrate
        0x08 => 1,               // sense interrupt status
        0x0A => 2,               // read id
        0x0D => 6,               // format
        0x0F => 3,               // seek
        0x10 => 1,               // version
        0x11 | 0x19 | 0x1D => 9, // scan
        0x14 => 1,               // reset standby
        0x15 => 1,               // set standby
        0x16 => 1,               // software reset
        _ => 1,
    }
}

impl Fdc {
    pub fn new() -> Self {
        Fdc {
            drives: [
                Drive { disk: None, cyl: 0, eject_inhibit: false, led_blink: false },
                Drive { disk: None, cyl: 0, eject_inhibit: false, led_blink: false },
                Drive { disk: None, cyl: 0, eject_inhibit: false, led_blink: false },
                Drive { disk: None, cyl: 0, eject_inhibit: false, led_blink: false },
            ],
            option_sel: 0,
            access: 0,
            phase: Phase::Command,
            cmd: [0; 9],
            cmd_len: 0,
            cmd_pos: 0,
            result: [0; 7],
            res_len: 0,
            res_pos: 0,
            exec: Exec::None,
            exec_at: 0,
            sense: vec![],
            seeking: 0,
            int: false,
            media_changed: false,
            irq_changed: true,
            srt_hut: 0,
            hlt_nd: 0,
            sectors_read: 0,
            sectors_written: 0,
        }
    }

    /// Controller reset (hardware reset line).
    pub fn reset(&mut self) {
        self.phase = Phase::Command;
        self.cmd_pos = 0;
        self.exec = Exec::None;
        self.seeking = 0;
        self.sense.clear();
        // Polling mode: one ready-change interrupt per drive.
        for d in 0..4u8 {
            self.sense.push((0xC0 | d, self.drives[d as usize].cyl));
        }
        self.set_int(true);
    }

    fn set_int(&mut self, v: bool) {
        if self.int != v {
            self.int = v;
            self.irq_changed = true;
        }
    }

    pub fn insert(&mut self, drive: usize, disk: Floppy) {
        self.drives[drive].disk = Some(disk);
        self.media_changed = true;
        self.irq_changed = true;
    }

    pub fn eject(&mut self, drive: usize) -> Option<Floppy> {
        let d = self.drives[drive].disk.take();
        if d.is_some() {
            self.media_changed = true;
            self.irq_changed = true;
        }
        d
    }

    fn ready(&self, drive: usize) -> bool {
        self.drives[drive].disk.is_some()
    }

    /// Main status register.
    fn msr(&self) -> u8 {
        let busy = self.seeking & 0x0F;
        match self.phase {
            Phase::Command => {
                if self.cmd_pos == 0 {
                    0x80 | busy
                } else {
                    0x90 | busy
                }
            }
            Phase::Exec => 0x10 | busy,
            Phase::Result => 0xD0 | busy,
        }
    }

    pub fn next_event(&self) -> u64 {
        if self.exec != Exec::None {
            self.exec_at
        } else {
            u64::MAX
        }
    }

    pub fn read(&mut self, reg: u32) -> u8 {
        match reg {
            0 => self.msr(),
            1 => {
                if self.phase == Phase::Result {
                    let v = self.result[self.res_pos];
                    self.res_pos += 1;
                    if self.res_pos == 1 {
                        // Reading the result clears INT (except Sense Int).
                        if self.sense.is_empty() {
                            self.set_int(false);
                        }
                    }
                    if self.res_pos >= self.res_len {
                        self.phase = Phase::Command;
                        self.cmd_pos = 0;
                    }
                    v
                } else {
                    0xFF
                }
            }
            2 => {
                let mut v = 0u8;
                for d in 0..4 {
                    if self.option_sel & (1 << d) != 0 && self.drives[d].disk.is_some() {
                        v |= 0x80;
                    }
                }
                v
            }
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, reg: u32, v: u8, now: u64) {
        match reg {
            1 => self.write_data(v, now),
            2 => {
                // Drive option select.
                for d in 0..4 {
                    if v & (1 << d) != 0 {
                        if v & 0x20 != 0 && !self.drives[d].eject_inhibit {
                            self.eject(d);
                        }
                        self.drives[d].eject_inhibit = v & 0x40 != 0;
                        self.drives[d].led_blink = v & 0x80 != 0;
                    }
                }
                self.option_sel = v & 0x0F;
            }
            3 => self.access = v,
            _ => {}
        }
    }

    pub fn motor_on(&self) -> bool {
        self.access & 0x80 != 0
    }
    pub fn access_drive(&self) -> usize {
        (self.access & 3) as usize
    }

    fn write_data(&mut self, v: u8, now: u64) {
        if self.phase != Phase::Command {
            return;
        }
        if self.cmd_pos == 0 {
            self.cmd_len = command_len(v);
        }
        self.cmd[self.cmd_pos] = v;
        self.cmd_pos += 1;
        if self.cmd_pos >= self.cmd_len {
            self.execute(now);
        }
    }

    fn finish(&mut self, res: &[u8], int: bool) {
        self.result[..res.len()].copy_from_slice(res);
        self.res_len = res.len();
        self.res_pos = 0;
        if res.is_empty() {
            self.phase = Phase::Command;
            self.cmd_pos = 0;
        } else {
            self.phase = Phase::Result;
        }
        if int {
            self.set_int(true);
        }
    }

    fn execute(&mut self, now: u64) {
        let op = self.cmd[0];
        let us = (self.cmd.get(1).copied().unwrap_or(0) & 3) as usize;
        match op & 0x1F {
            0x03 => {
                self.srt_hut = self.cmd[1];
                self.hlt_nd = self.cmd[2];
                self.finish(&[], false);
            }
            0x04 => {
                let hd = (self.cmd[1] >> 2) & 1;
                let d = &self.drives[us];
                let mut st3 = (hd << 2) | us as u8 | 0x08;
                if self.ready(us) {
                    st3 |= 0x20;
                }
                if d.cyl == 0 {
                    st3 |= 0x10;
                }
                if d.disk.as_ref().map(|f| f.write_protect).unwrap_or(true) {
                    st3 |= 0x40;
                }
                self.finish(&[st3], false);
            }
            0x07 => {
                self.seeking |= 1 << us;
                self.exec = Exec::Recalibrate { drive: us };
                self.exec_at = now + 2000;
                self.phase = Phase::Command;
                self.cmd_pos = 0;
            }
            0x0F => {
                self.seeking |= 1 << us;
                self.exec = Exec::Seek { drive: us, cyl: self.cmd[2] };
                self.exec_at = now + 2000;
                self.phase = Phase::Command;
                self.cmd_pos = 0;
            }
            0x08 => {
                if let Some((st0, pcn)) = if self.sense.is_empty() { None } else { Some(self.sense.remove(0)) } {
                    if self.sense.is_empty() {
                        self.set_int(false);
                    }
                    self.finish(&[st0, pcn], false);
                } else {
                    self.finish(&[0x80], false);
                }
            }
            0x10 => self.finish(&[0x90], false),
            0x14 | 0x15 => self.finish(&[], false),
            0x16 => {
                self.reset();
            }
            0x06 | 0x0C | 0x05 | 0x09 | 0x0A | 0x0D | 0x02 => {
                if !self.ready(us) {
                    let hd = (self.cmd[1] >> 2) & 1;
                    let st0 = 0x48 | (hd << 2) | us as u8;
                    let (c, h, r, n) = (self.cmd[2], self.cmd[3], self.cmd[4], self.cmd[5]);
                    self.finish(&[st0, 0, 0, c, h, r, n], true);
                    return;
                }
                self.exec = match op & 0x1F {
                    0x06 | 0x02 => Exec::Read { deleted: false },
                    0x0C => Exec::Read { deleted: true },
                    0x05 => Exec::Write { deleted: false },
                    0x09 => Exec::Write { deleted: true },
                    0x0A => Exec::ReadId,
                    _ => Exec::Format,
                };
                self.phase = Phase::Exec;
                self.exec_at = now + 1500;
            }
            _ => self.finish(&[0x80], false),
        }
    }

    /// Run a due command. `dma` is channel 0 of the DMAC.
    pub fn run_due(&mut self, now: u64, dma: &mut dyn DmaPort) {
        if self.exec == Exec::None || now < self.exec_at {
            return;
        }
        let exec = self.exec;
        self.exec = Exec::None;
        match exec {
            Exec::None => {}
            Exec::Seek { drive, cyl } => {
                self.drives[drive].cyl = cyl;
                self.seeking &= !(1 << drive);
                self.sense.push((0x20 | drive as u8, cyl));
                self.set_int(true);
            }
            Exec::Recalibrate { drive } => {
                self.drives[drive].cyl = 0;
                self.seeking &= !(1 << drive);
                self.sense.push((0x20 | drive as u8, 0));
                self.set_int(true);
            }
            Exec::Read { .. } => self.exec_read(dma),
            Exec::Write { .. } => self.exec_write(dma),
            Exec::ReadId => {
                let us = (self.cmd[1] & 3) as usize;
                let hd = (self.cmd[1] >> 2) & 1;
                let c = self.drives[us].cyl;
                let n = self.drives[us].disk.as_ref().map(|f| f.geom.n).unwrap_or(3);
                self.finish(&[(hd << 2) | us as u8, 0, 0, c, hd, 1, n], true);
            }
            Exec::Format => self.exec_format(dma),
        }
    }

    fn exec_read(&mut self, dma: &mut dyn DmaPort) {
        let us = (self.cmd[1] & 3) as usize;
        let mut hd = (self.cmd[1] >> 2) & 1;
        let mt = self.cmd[0] & 0x80 != 0;
        let (mut c, mut h, mut r, n, eot) = (self.cmd[2], self.cmd[3], self.cmd[4], self.cmd[5], self.cmd[6]);
        let (mut st0, mut st1, st2) = ((hd << 2) | us as u8, 0u8, 0u8);
        let mut buf = vec![0u8; 128usize << n.min(7)];
        loop {
            let disk = match self.drives[us].disk.as_mut() {
                Some(d) => d,
                None => {
                    st0 |= 0x48;
                    break;
                }
            };
            let off = match disk.sector_offset(c, h, r, n) {
                Some(o) => o,
                None => {
                    st0 |= 0x40;
                    st1 |= 0x04; // ND: no data
                    break;
                }
            };
            if !disk.image.read(off, &mut buf) {
                st0 |= 0x40;
                st1 |= 0x20; // DE
                break;
            }
            self.sectors_read += 1;
            let mut tc = false;
            for &b in buf.iter() {
                match dma.put(b) {
                    Dma::Ok => {}
                    Dma::Tc => tc = true,
                    Dma::Stop => {
                        tc = true;
                    }
                }
            }
            // Advance to the next sector.
            if r == eot {
                r = 1;
                if mt && h == 0 {
                    h = 1;
                    hd = 1;
                    st0 = (st0 & !0x04) | (hd << 2);
                    if tc {
                        break;
                    }
                    continue;
                }
                c = c.wrapping_add(1);
                if mt {
                    h = 0;
                }
                if !tc {
                    // End of cylinder without terminal count.
                    st0 |= 0x40;
                    st1 |= 0x80;
                }
                break;
            }
            r += 1;
            if tc {
                break;
            }
        }
        self.finish(&[st0, st1, st2, c, h, r, n], true);
    }

    fn exec_write(&mut self, dma: &mut dyn DmaPort) {
        let us = (self.cmd[1] & 3) as usize;
        let mut hd = (self.cmd[1] >> 2) & 1;
        let mt = self.cmd[0] & 0x80 != 0;
        let (mut c, mut h, mut r, n, eot) = (self.cmd[2], self.cmd[3], self.cmd[4], self.cmd[5], self.cmd[6]);
        let (mut st0, mut st1, st2) = ((hd << 2) | us as u8, 0u8, 0u8);
        let size = 128usize << n.min(7);
        let mut buf = vec![0u8; size];
        loop {
            let wp = self.drives[us].disk.as_ref().map(|d| d.write_protect).unwrap_or(true);
            if wp {
                st0 |= 0x40;
                st1 |= 0x02; // NW
                break;
            }
            let off = match self.drives[us].disk.as_ref().and_then(|d| d.sector_offset(c, h, r, n)) {
                Some(o) => o,
                None => {
                    st0 |= 0x40;
                    st1 |= 0x04;
                    break;
                }
            };
            let mut tc = false;
            for b in buf.iter_mut() {
                let (v, s) = dma.get();
                *b = v;
                if s != Dma::Ok {
                    tc = true;
                }
            }
            if let Some(d) = self.drives[us].disk.as_mut() {
                d.image.write(off, &buf);
            }
            self.sectors_written += 1;
            if r == eot {
                r = 1;
                if mt && h == 0 {
                    h = 1;
                    hd = 1;
                    st0 = (st0 & !0x04) | (hd << 2);
                    if tc {
                        break;
                    }
                    continue;
                }
                c = c.wrapping_add(1);
                if mt {
                    h = 0;
                }
                if !tc {
                    st0 |= 0x40;
                    st1 |= 0x80;
                }
                break;
            }
            r += 1;
            if tc {
                break;
            }
        }
        self.finish(&[st0, st1, st2, c, h, r, n], true);
    }

    fn exec_format(&mut self, dma: &mut dyn DmaPort) {
        let us = (self.cmd[1] & 3) as usize;
        let hd = (self.cmd[1] >> 2) & 1;
        let (n, sc, fill) = (self.cmd[2], self.cmd[3], self.cmd[5]);
        let c0 = self.drives[us].cyl;
        let mut st0 = (hd << 2) | us as u8;
        let mut st1 = 0;
        let size = 128usize << n.min(7);
        let data = vec![fill; size];
        for _ in 0..sc {
            let mut id = [0u8; 4];
            for b in id.iter_mut() {
                *b = dma.get().0;
            }
            match self.drives[us].disk.as_mut() {
                Some(d) if !d.write_protect => {
                    if let Some(off) = d.sector_offset(id[0], id[1], id[2], id[3]) {
                        d.image.write(off, &data);
                    }
                }
                _ => {
                    st0 |= 0x40;
                    st1 |= 0x02;
                }
            }
        }
        self.finish(&[st0, st1, 0, c0, hd, 1, n], true);
    }
}

impl Default for Fdc {
    fn default() -> Self {
        Self::new()
    }
}

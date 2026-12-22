//! Write-back cache of flash sectors.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;
use flashfs::flash::{update_sector, Flash, Update, SECTOR};
use flashfs::Storage;

const NONE: u16 = u16::MAX;

/// Result of one `flush_step`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flush {
    /// Everything is in flash.
    Clean,
    Stored(Update),
    /// The flash did not take the sector at this offset. It stays in RAM,
    /// but is not tried again until it is written to.
    Failed(u32),
}

pub struct Cache<F: Flash> {
    flash: F,
    /// Slot holding each sector, or `NONE`.
    slot_of: Vec<u16>,
    /// Sector held by each slot, or `NONE`.
    sector_of: Vec<u16>,
    /// Data of the slots in use (`SECTOR` bytes each).
    data: Vec<u8>,
    max_slots: usize,
    /// Sectors not stored yet, oldest first, and the same as flags.
    dirty: VecDeque<u16>,
    is_dirty: Vec<bool>,
    /// Next slot to consider for reuse.
    hand: usize,
    new: Box<[u8; SECTOR]>,
    work: Box<[u8; SECTOR]>,
    /// Sectors the flash refused.
    pub failures: u32,
}

impl<F: Flash> Cache<F> {
    /// `max_slots`: sectors kept in RAM (4 KB each, allocated at once).
    pub fn new(flash: F, max_slots: usize) -> Self {
        let sectors = (flash.size() as usize / SECTOR).min(NONE as usize);
        let max_slots = max_slots.clamp(1, sectors.max(1));
        Cache {
            flash,
            slot_of: vec![NONE; sectors],
            sector_of: Vec::with_capacity(max_slots),
            data: Vec::with_capacity(max_slots * SECTOR),
            max_slots,
            dirty: VecDeque::new(),
            is_dirty: vec![false; sectors],
            hand: 0,
            new: Box::new([0; SECTOR]),
            work: Box::new([0; SECTOR]),
            failures: 0,
        }
    }

    pub fn size(&self) -> u32 {
        (self.slot_of.len() * SECTOR) as u32
    }

    /// Bytes waiting to be stored.
    pub fn unsaved(&self) -> usize {
        self.dirty.len() * SECTOR
    }

    pub fn flash(&mut self) -> &mut F {
        &mut self.flash
    }

    /// Store the sector that has waited longest.
    pub fn flush_step(&mut self) -> Flush {
        let Some(sector) = self.dirty.pop_front() else { return Flush::Clean };
        let sector = sector as usize;
        self.is_dirty[sector] = false;
        let slot = self.slot_of[sector] as usize;
        self.new.copy_from_slice(&self.data[slot * SECTOR..(slot + 1) * SECTOR]);
        let offset = (sector * SECTOR) as u32;
        match update_sector(&mut self.flash, offset, &self.new, &mut self.work) {
            Some(u) => Flush::Stored(u),
            None => {
                self.failures += 1;
                Flush::Failed(offset)
            }
        }
    }

    /// Slot for `sector`, filled from flash if `load`.
    fn slot(&mut self, sector: usize, load: bool) -> Option<usize> {
        if self.slot_of[sector] != NONE {
            return Some(self.slot_of[sector] as usize);
        }
        let slot = if self.sector_of.len() < self.max_slots {
            self.sector_of.push(NONE);
            self.data.resize(self.sector_of.len() * SECTOR, 0);
            self.sector_of.len() - 1
        } else {
            // Take one that is stored; if there is none, store one first.
            let n = self.sector_of.len();
            loop {
                let found = (0..n).map(|i| (self.hand + i) % n).find(|&s| match self.sector_of[s] {
                    NONE => true,
                    held => !self.is_dirty[held as usize],
                });
                if let Some(s) = found {
                    self.hand = (s + 1) % n;
                    break s;
                }
                if let Flush::Failed(_) = self.flush_step() {
                    return None;
                }
            }
        };
        let old = self.sector_of[slot];
        if old != NONE {
            self.slot_of[old as usize] = NONE;
        }
        self.sector_of[slot] = sector as u16;
        self.slot_of[sector] = slot as u16;
        if load && !self.flash.read((sector * SECTOR) as u32, &mut self.data[slot * SECTOR..(slot + 1) * SECTOR]) {
            // The slot holds nothing useful: free it.
            self.slot_of[sector] = NONE;
            self.sector_of[slot] = NONE;
            return None;
        }
        Some(slot)
    }

    fn in_range(&self, offset: u32, len: usize) -> bool {
        offset as u64 + len as u64 <= self.size() as u64
    }
}

impl<F: Flash> Storage for Cache<F> {
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool {
        if !self.in_range(offset, buf.len()) {
            return false;
        }
        let mut pos = offset as usize;
        let mut rest = buf;
        while !rest.is_empty() {
            let within = pos % SECTOR;
            let n = (SECTOR - within).min(rest.len());
            let (head, tail) = rest.split_at_mut(n);
            match self.slot_of[pos / SECTOR] {
                NONE => {
                    if !self.flash.read(pos as u32, head) {
                        return false;
                    }
                }
                s => head.copy_from_slice(&self.data[s as usize * SECTOR + within..][..n]),
            }
            rest = tail;
            pos += n;
        }
        true
    }

    /// Kept in RAM until `flush_step` stores it.
    fn write(&mut self, offset: u32, data: &[u8]) -> bool {
        if !self.in_range(offset, data.len()) {
            return false;
        }
        let mut pos = offset as usize;
        let mut rest = data;
        while !rest.is_empty() {
            let (sector, within) = (pos / SECTOR, pos % SECTOR);
            let n = (SECTOR - within).min(rest.len());
            let Some(slot) = self.slot(sector, n < SECTOR) else { return false };
            self.data[slot * SECTOR + within..][..n].copy_from_slice(&rest[..n]);
            if !self.is_dirty[sector] {
                self.is_dirty[sector] = true;
                self.dirty.push_back(sector as u16);
            }
            rest = &rest[n..];
            pos += n;
        }
        true
    }
}

//! A floppy image read from a FAT16 volume (in flash), with written blocks
//! kept in RAM (copy-on-write). They are lost at power off unless `save`
//! writes them into the file.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;
use flashfs::{File, Storage};
use x68k_core::disk::DiskImage;

const BLOCK: usize = 1024;
/// Most blocks written in one go by `save`.
const RUN: u32 = 64;

pub struct CowDisk<S: Storage> {
    storage: Rc<RefCell<S>>,
    file: File,
    overlay: BTreeMap<u32, Box<[u8; BLOCK]>>,
}

impl<S: Storage> CowDisk<S> {
    pub fn new(storage: Rc<RefCell<S>>, file: File) -> Self {
        CowDisk { storage, file, overlay: BTreeMap::new() }
    }

    /// Number of 1 KB blocks kept in RAM.
    pub fn dirty_blocks(&self) -> usize {
        self.overlay.len()
    }

    fn read_base(&self, offset: usize, buf: &mut [u8]) -> bool {
        self.file.read_at(&mut *self.storage.borrow_mut(), offset as u32, buf)
    }
}

impl<S: Storage> DiskImage for CowDisk<S> {
    fn len(&self) -> usize {
        self.file.size as usize
    }

    fn read(&mut self, offset: usize, buf: &mut [u8]) -> bool {
        if offset + buf.len() > self.len() {
            return false;
        }
        if self.overlay.is_empty() {
            return self.read_base(offset, buf);
        }
        let mut pos = offset;
        let mut done = 0;
        while done < buf.len() {
            let blk = (pos / BLOCK) as u32;
            let within = pos % BLOCK;
            let n = (BLOCK - within).min(buf.len() - done);
            match self.overlay.get(&blk) {
                Some(b) => buf[done..done + n].copy_from_slice(&b[within..within + n]),
                None => {
                    if !self.read_base(pos, &mut buf[done..done + n]) {
                        return false;
                    }
                }
            }
            pos += n;
            done += n;
        }
        true
    }

    fn write(&mut self, offset: usize, data: &[u8]) -> bool {
        if offset + data.len() > self.len() {
            return false;
        }
        let mut pos = offset;
        let mut done = 0;
        while done < data.len() {
            let blk = (pos / BLOCK) as u32;
            let within = pos % BLOCK;
            let n = (BLOCK - within).min(data.len() - done);
            if !self.overlay.contains_key(&blk) {
                let mut b = Box::new([0u8; BLOCK]);
                let start = blk as usize * BLOCK;
                let len = BLOCK.min(self.len() - start);
                if !self.read_base(start, &mut b[..len]) {
                    return false;
                }
                self.overlay.insert(blk, b);
            }
            let b = self.overlay.get_mut(&blk).unwrap();
            b[within..within + n].copy_from_slice(&data[done..done + n]);
            pos += n;
            done += n;
        }
        true
    }

    fn unsaved(&self) -> usize {
        self.overlay.len() * BLOCK
    }

    fn save(&mut self) -> bool {
        // Neighbouring blocks together: they share flash sectors.
        while let Some((&first, _)) = self.overlay.first_key_value() {
            let mut data = Vec::new();
            let mut end = first;
            while let (Some(b), true) = (self.overlay.get(&end), end - first < RUN) {
                data.extend_from_slice(&b[..]);
                end += 1;
            }
            let start = first as usize * BLOCK;
            data.truncate(self.len() - start);
            if !self.file.write_at(&mut *self.storage.borrow_mut(), start as u32, &data) {
                return false;
            }
            self.overlay = self.overlay.split_off(&end);
        }
        true
    }
}

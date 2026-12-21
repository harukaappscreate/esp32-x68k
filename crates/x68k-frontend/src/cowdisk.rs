//! A floppy image read from a FAT16 volume (in flash), with written blocks
//! kept in RAM (copy-on-write). Writes are lost at power off; saving them
//! comes with the USB mass storage in stage 4.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use core::cell::RefCell;
use flashfs::{File, Storage};
use x68k_core::disk::DiskImage;

const BLOCK: usize = 1024;

pub struct CowDisk<S: Storage> {
    storage: Rc<RefCell<S>>,
    file: File,
    overlay: BTreeMap<u32, Box<[u8; BLOCK]>>,
}

impl<S: Storage> CowDisk<S> {
    pub fn new(storage: Rc<RefCell<S>>, file: File) -> Self {
        CowDisk { storage, file, overlay: BTreeMap::new() }
    }

    /// Number of 1 KB blocks written since start.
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
}

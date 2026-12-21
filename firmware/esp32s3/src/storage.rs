//! The "x68k" flash partition: a FAT16 volume with the ROMs and floppy
//! images, and floppy images read straight from flash.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Writes from the X68000 to a floppy are kept in PSRAM only (lost at power
//! off), see `x68k_frontend::cowdisk`.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use esp_bootloader_esp_idf::partitions;
use esp_storage::FlashStorage;
use flashfs::{File, Storage, Volume};
use x68k_frontend::cowdisk::CowDisk;

pub const PARTITION_LABEL: &str = "x68k";

/// Byte-addressed access to one flash partition.
pub struct Partition {
    flash: FlashStorage<'static>,
    base: u32,
    len: u32,
}

impl Storage for Partition {
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool {
        if offset as u64 + buf.len() as u64 > self.len as u64 {
            return false;
        }
        self.flash.read(self.base + offset, buf).is_ok()
    }
}

pub type Shared = Rc<RefCell<Partition>>;

/// Find the x68k partition in the partition table.
pub fn open_partition(mut flash: FlashStorage<'static>) -> Result<Shared, String> {
    let mut buf = [0u8; partitions::PARTITION_TABLE_MAX_LEN];
    let table = partitions::read_partition_table(&mut flash, &mut buf)
        .map_err(|e| alloc::format!("partition table: {:?}", e))?;
    let mut found = None;
    for p in table.iter() {
        if p.label_as_str() == PARTITION_LABEL {
            found = Some((p.offset(), p.len()));
        }
    }
    let (base, len) =
        found.ok_or_else(|| alloc::format!("no \"{}\" partition (flash with partitions.csv)", PARTITION_LABEL))?;
    Ok(Rc::new(RefCell::new(Partition { flash, base, len })))
}

pub struct Fs {
    pub part: Shared,
    pub vol: Volume,
}

impl Fs {
    pub fn mount(part: Shared) -> Result<Fs, String> {
        let vol = Volume::mount(&mut *part.borrow_mut()).map_err(|e| alloc::format!("FAT16 volume: {:?}", e))?;
        Ok(Fs { part, vol })
    }

    pub fn list(&self) -> Vec<flashfs::DirEntry> {
        self.vol.list(&mut *self.part.borrow_mut()).unwrap_or_default()
    }

    /// Read a whole file into memory (PSRAM for large files).
    pub fn read_file(&self, name: &str) -> Option<Vec<u8>> {
        let mut p = self.part.borrow_mut();
        let e = self.vol.find(&mut *p, name).ok()??;
        let f = File::open(&self.vol, &mut *p, &e).ok()?;
        let mut data = vec![0u8; f.size as usize];
        if f.read_at(&mut *p, 0, &mut data) {
            Some(data)
        } else {
            None
        }
    }

    /// A floppy image backed by the file in flash (writes stay in RAM).
    pub fn disk(&self, name: &str) -> Option<CowDisk<Partition>> {
        let file = {
            let mut p = self.part.borrow_mut();
            let e = self.vol.find(&mut *p, name).ok()??;
            File::open(&self.vol, &mut *p, &e).ok()?
        };
        Some(CowDisk::new(self.part.clone(), file))
    }
}

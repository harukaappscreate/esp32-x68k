//! The "x68k" flash partition: a FAT16 volume with the ROMs and floppy
//! images, and floppy images read straight from flash.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Writes from the X68000 to a floppy are kept in PSRAM, and written into the
//! file on request only, see `x68k_frontend::cowdisk`.
//!
//! Everything that changes the flash goes through `Partition`, which cannot
//! reach anything outside the x68k partition (bootloader, partition table and
//! the program itself).

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::sync::atomic::{AtomicBool, Ordering};
use esp_bootloader_esp_idf::partitions;
use esp_hal::time::{Duration, Instant};
use esp_storage::FlashStorage;
use flashfs::flash::{self, Flash, PAGE, SECTOR};
use flashfs::{File, Storage, Volume};
use x68k_frontend::cowdisk::CowDisk;

pub const PARTITION_LABEL: &str = "x68k";

// ---------------------------------------------------------------------------
// While the flash is erased or written, nothing can be read from it, which
// includes program code. The core that writes runs from ROM and internal RAM
// with interrupts off; the other core has to wait in internal RAM.

/// Core 1 is running and calls `wait_if_asked` all the time.
static CORE1_RUNS: AtomicBool = AtomicBool::new(false);
static WAIT_PLEASE: AtomicBool = AtomicBool::new(false);
static CORE1_WAITS: AtomicBool = AtomicBool::new(false);

/// Core 1: say so once before the first `wait_if_asked`.
pub fn core1_started() {
    CORE1_RUNS.store(true, Ordering::Release);
}

/// Core 1: wait here while core 0 writes to the flash.
#[inline(always)]
pub fn wait_if_asked() {
    if WAIT_PLEASE.load(Ordering::Acquire) {
        esp_hal::xtensa_lx::interrupt::free(wait_in_ram);
    }
}

#[esp_hal::ram]
fn wait_in_ram() {
    CORE1_WAITS.store(true, Ordering::Release);
    while WAIT_PLEASE.load(Ordering::Acquire) {}
    CORE1_WAITS.store(false, Ordering::Release);
}

/// Core 0: run `f` while core 1 waits. `None` if it does not come to
/// `wait_if_asked`.
fn with_core1_waiting<R>(f: impl FnOnce() -> R) -> Option<R> {
    if !CORE1_RUNS.load(Ordering::Acquire) {
        return Some(f());
    }
    WAIT_PLEASE.store(true, Ordering::Release);
    let start = Instant::now();
    let mut result = None;
    loop {
        if CORE1_WAITS.load(Ordering::Acquire) {
            result = Some(f());
            break;
        }
        // Longer than any part of the drawing takes.
        if start.elapsed() > Duration::from_millis(1000) {
            break;
        }
    }
    WAIT_PLEASE.store(false, Ordering::Release);
    // Until it has left: the next request must not see the old answer.
    while CORE1_WAITS.load(Ordering::Acquire) {}
    result
}

/// Byte-addressed access to one flash partition.
pub struct Partition {
    flash: FlashStorage<'static>,
    base: u32,
    len: u32,
}

/// Only for callers that know that core 1 waits or does not run:
/// `Partition::write` (below) and `drive`.
impl Flash for Partition {
    fn size(&self) -> u32 {
        self.len
    }
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool {
        Storage::read(self, offset, buf)
    }
    fn erase_sector(&mut self, offset: u32) -> bool {
        let n = SECTOR as u32;
        if offset % n != 0 || offset >= self.len || self.len - offset < n {
            return false;
        }
        self.flash.erase(self.base + offset, self.base + offset + n).is_ok()
    }
    fn program(&mut self, offset: u32, data: &[u8]) -> bool {
        if data.len() > PAGE || offset > self.len || self.len - offset < data.len() as u32 {
            return false;
        }
        // From aligned internal RAM (the stack), not from PSRAM.
        #[repr(align(4))]
        struct Aligned([u8; PAGE]);
        let mut page = Aligned([0xFF; PAGE]);
        page.0[..data.len()].copy_from_slice(data);
        self.flash.write_nor(self.base + offset, &page.0[..data.len()]).is_ok()
    }
}

impl Storage for Partition {
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool {
        if offset as u64 + buf.len() as u64 > self.len as u64 {
            return false;
        }
        self.flash.read(self.base + offset, buf).is_ok()
    }

    /// Slow: every 4 KB sector touched takes tens of milliseconds.
    fn write(&mut self, offset: u32, data: &[u8]) -> bool {
        let (mut new, mut work) = (Box::new([0u8; SECTOR]), Box::new([0u8; SECTOR]));
        let mut done = 0;
        while done < data.len() {
            let at = offset + done as u32;
            let n = (SECTOR - at as usize % SECTOR).min(data.len() - done);
            // Core 1 goes on between the sectors and keeps USB alive.
            let ok = with_core1_waiting(|| flash::write_range(self, at, &data[done..done + n], &mut new, &mut work));
            if ok != Some(true) {
                return false;
            }
            done += n;
        }
        true
    }
}

pub type Shared = Rc<RefCell<Partition>>;

/// The partition for `usbdrive::cache` (core 1 does not run then).
pub struct Raw(pub Shared);

impl Flash for Raw {
    fn size(&self) -> u32 {
        Flash::size(&*self.0.borrow())
    }
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool {
        Storage::read(&mut *self.0.borrow_mut(), offset, buf)
    }
    fn erase_sector(&mut self, offset: u32) -> bool {
        self.0.borrow_mut().erase_sector(offset)
    }
    fn program(&mut self, offset: u32, data: &[u8]) -> bool {
        self.0.borrow_mut().program(offset, data)
    }
}

/// Find the x68k partition in the partition table.
pub fn open_partition(flash: FlashStorage<'static>) -> Result<Shared, String> {
    // Safety: core 1 is kept out of the flash by `with_core1_waiting`.
    let mut flash = unsafe { flash.multicore_ignore() };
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

    /// A floppy image backed by the file in flash (writes stay in RAM until
    /// they are saved).
    pub fn disk(&self, name: &str) -> Option<CowDisk<Partition>> {
        let file = {
            let mut p = self.part.borrow_mut();
            let e = self.vol.find(&mut *p, name).ok()??;
            File::open(&self.vol, &mut *p, &e).ok()?
        };
        Some(CowDisk::new(self.part.clone(), file))
    }
}

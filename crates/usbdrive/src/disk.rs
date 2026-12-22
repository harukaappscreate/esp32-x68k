//! The cache as the drive that the computer sees, and when to store it.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::cache::{Cache, Flush};
use crate::msc::{Drive, BLOCK};
use flashfs::flash::Flash;
use flashfs::Storage;

/// Storing starts when the computer has been quiet for this long. Until then
/// it would only slow down the copy, and store the file table many times.
const QUIET_MS: u64 = 700;
/// The computer waits for "store everything" (`Drive::sync`) at most this
/// long; computers give up on a command after some tens of seconds. The rest
/// is stored after that.
const SYNC_MS: u64 = 8000;

pub struct Disk<F: Flash> {
    pub cache: Cache<F>,
    now: u64,
    last_use: u64,
    sync_start: Option<u64>,
    ejected: bool,
    /// Largest `unsaved()` since everything was stored.
    peak: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    /// Bytes not in flash yet.
    pub unsaved: usize,
    /// The most there were since the drive was last clean.
    pub peak: usize,
    /// Sectors that the flash did not take.
    pub failures: u32,
    /// Taken out by the computer.
    pub ejected: bool,
}

impl<F: Flash> Disk<F> {
    pub fn new(cache: Cache<F>) -> Self {
        Disk { cache, now: 0, last_use: 0, sync_start: None, ejected: false, peak: 0 }
    }

    /// Call this all the time, with the time in milliseconds. Stores at most
    /// one sector per call.
    pub fn poll(&mut self, now: u64) -> Status {
        self.now = now;
        if self.cache.unsaved() > 0 && (self.ejected || now.saturating_sub(self.last_use) >= QUIET_MS) {
            self.cache.flush_step();
        }
        let unsaved = self.cache.unsaved();
        self.peak = if unsaved == 0 { 0 } else { self.peak.max(unsaved) };
        Status { unsaved, peak: self.peak, failures: self.cache.failures, ejected: self.ejected }
    }
}

impl<F: Flash> Drive for Disk<F> {
    fn blocks(&self) -> u32 {
        self.cache.size() / BLOCK as u32
    }
    fn read(&mut self, block: u32, buf: &mut [u8]) -> bool {
        self.last_use = self.now;
        self.cache.read(block * BLOCK as u32, buf)
    }
    fn write(&mut self, block: u32, data: &[u8]) -> bool {
        self.last_use = self.now;
        self.cache.write(block * BLOCK as u32, data)
    }
    fn sync(&mut self) -> bool {
        let start = *self.sync_start.get_or_insert(self.now);
        let done = self.cache.flush_step() == Flush::Clean || self.now.saturating_sub(start) >= SYNC_MS;
        if done {
            self.sync_start = None;
        }
        done
    }
    fn eject(&mut self) {
        self.ejected = true;
    }
    fn ejected(&self) -> bool {
        self.ejected
    }
}

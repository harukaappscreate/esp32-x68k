//! Minimal read-only FAT16 reader for a flash partition.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! The partition holds an MBR with one FAT16 volume (made by
//! `tools/make_flashfs.py`, or later written by a PC over USB mass storage).
//! Only the root directory is read. A file is turned into a list of extents
//! (byte ranges of the partition), so that reading a file is a direct read
//! from flash with no FAT walk per access.

#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// Byte-addressed read access to the partition.
pub trait Storage {
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Io,
    NoVolume,
    NotFat16,
}

#[derive(Debug, Clone)]
pub struct DirEntry {
    /// "NAME.EXT"
    pub name: String,
    pub size: u32,
    pub first_cluster: u16,
}

/// A contiguous piece of a file: `len` bytes at partition offset `offset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    pub offset: u32,
    pub len: u32,
}

#[derive(Debug, Clone)]
pub struct Volume {
    fat_offset: u32,
    root_offset: u32,
    root_entries: u32,
    data_offset: u32,
    cluster_bytes: u32,
    clusters: u32,
}

fn le16(b: &[u8], o: usize) -> u32 {
    u16::from_le_bytes([b[o], b[o + 1]]) as u32
}
fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

impl Volume {
    /// Find the FAT16 volume: through the MBR, or a volume starting at 0.
    pub fn mount(s: &mut dyn Storage) -> Result<Volume, Error> {
        let mut sec = [0u8; 512];
        if !s.read(0, &mut sec) {
            return Err(Error::Io);
        }
        if sec[510] != 0x55 || sec[511] != 0xAA {
            return Err(Error::NoVolume);
        }
        let is_bpb = |b: &[u8]| (b[0] == 0xEB || b[0] == 0xE9) && le16(b, 11) == 512;
        let base = if is_bpb(&sec) {
            0
        } else {
            let p = &sec[446..462];
            if !matches!(p[4], 0x01 | 0x04 | 0x06 | 0x0E) {
                return Err(Error::NoVolume);
            }
            let lba = le32(p, 8);
            if !s.read(lba * 512, &mut sec) {
                return Err(Error::Io);
            }
            lba * 512
        };
        let bps = le16(&sec, 11);
        let spc = sec[13] as u32;
        let rsv = le16(&sec, 14);
        let nfats = sec[16] as u32;
        let root_entries = le16(&sec, 17);
        let total = match le16(&sec, 19) {
            0 => le32(&sec, 32),
            n => n,
        };
        let fat_sectors = le16(&sec, 22);
        if bps != 512 || spc == 0 || nfats == 0 || fat_sectors == 0 {
            return Err(Error::NotFat16);
        }
        let root_sectors = (root_entries * 32).div_ceil(512);
        let data_sector = rsv + nfats * fat_sectors + root_sectors;
        let clusters = (total - data_sector) / spc;
        if !(4085..65525).contains(&clusters) {
            return Err(Error::NotFat16);
        }
        Ok(Volume {
            fat_offset: base + rsv * 512,
            root_offset: base + (rsv + nfats * fat_sectors) * 512,
            root_entries,
            data_offset: base + data_sector * 512,
            cluster_bytes: spc * 512,
            clusters,
        })
    }

    /// Files in the root directory (no volume labels, directories or LFN entries).
    pub fn list(&self, s: &mut dyn Storage) -> Result<Vec<DirEntry>, Error> {
        let mut out = Vec::new();
        let mut e = [0u8; 32];
        for i in 0..self.root_entries {
            if !s.read(self.root_offset + i * 32, &mut e) {
                return Err(Error::Io);
            }
            match e[0] {
                0x00 => break,
                0xE5 => continue,
                _ => {}
            }
            let attr = e[11];
            if attr == 0x0F || attr & 0x18 != 0 {
                continue;
            }
            let mut name = String::new();
            for &c in e[0..8].iter().take_while(|&&c| c != b' ') {
                name.push(c as char);
            }
            if e[8] != b' ' {
                name.push('.');
                for &c in e[8..11].iter().take_while(|&&c| c != b' ') {
                    name.push(c as char);
                }
            }
            out.push(DirEntry { name, size: le32(&e, 28), first_cluster: le16(&e, 26) as u16 });
        }
        Ok(out)
    }

    pub fn find(&self, s: &mut dyn Storage, name: &str) -> Result<Option<DirEntry>, Error> {
        Ok(self.list(s)?.into_iter().find(|e| e.name.eq_ignore_ascii_case(name)))
    }

    /// The extents of a file, following its cluster chain.
    pub fn extents(&self, s: &mut dyn Storage, e: &DirEntry) -> Result<Vec<Extent>, Error> {
        let mut out: Vec<Extent> = vec![];
        let mut remaining = e.size;
        let mut c = e.first_cluster as u32;
        let mut guard = 0;
        while remaining > 0 && (2..self.clusters + 2).contains(&c) && guard <= self.clusters {
            guard += 1;
            let len = remaining.min(self.cluster_bytes);
            let off = self.data_offset + (c - 2) * self.cluster_bytes;
            match out.last_mut() {
                Some(last) if last.offset + last.len == off => last.len += len,
                _ => out.push(Extent { offset: off, len }),
            }
            remaining -= len;
            let mut b = [0u8; 2];
            if !s.read(self.fat_offset + c * 2, &mut b) {
                return Err(Error::Io);
            }
            c = u16::from_le_bytes(b) as u32;
        }
        if remaining > 0 {
            return Err(Error::NotFat16);
        }
        Ok(out)
    }
}

/// A file as extents of the partition.
#[derive(Debug, Clone)]
pub struct File {
    pub size: u32,
    pub extents: Vec<Extent>,
}

impl File {
    pub fn open(vol: &Volume, s: &mut dyn Storage, e: &DirEntry) -> Result<File, Error> {
        Ok(File { size: e.size, extents: vol.extents(s, e)? })
    }

    /// Read `buf.len()` bytes at file offset `off`.
    pub fn read_at(&self, s: &mut dyn Storage, mut off: u32, mut buf: &mut [u8]) -> bool {
        if off as u64 + buf.len() as u64 > self.size as u64 {
            return false;
        }
        let mut base = 0u32;
        for x in &self.extents {
            if buf.is_empty() {
                break;
            }
            if off < base + x.len {
                let within = off - base;
                let n = ((x.len - within) as usize).min(buf.len());
                let (head, tail) = buf.split_at_mut(n);
                if !s.read(x.offset + within, head) {
                    return false;
                }
                buf = tail;
                off += n as u32;
            }
            base += x.len;
        }
        buf.is_empty()
    }
}

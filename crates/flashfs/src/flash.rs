//! Changing NOR flash one 4 KB sector at a time.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Flash can only turn 1 bits into 0 bits; the way back is erasing a whole
//! sector. `update_sector` does as little of both as possible.

use crate::Storage;

pub const SECTOR: usize = 4096;
/// Largest piece given to `Flash::program`, which also never crosses a
/// multiple of it.
pub const PAGE: usize = 256;

/// A region of NOR flash. Offsets are relative to the region.
pub trait Flash {
    /// Size in bytes, a multiple of `SECTOR`.
    fn size(&self) -> u32;
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool;
    /// Set the sector at `offset` (a multiple of `SECTOR`) to 0xFF.
    fn erase_sector(&mut self, offset: u32) -> bool;
    /// Clear the bits that are 0 in `data` (within one `PAGE`).
    fn program(&mut self, offset: u32, data: &[u8]) -> bool;
}

/// What `update_sector` had to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Update {
    /// The flash already held this data.
    Same,
    Programmed,
    Erased,
}

/// Make the sector at `offset` contain `new`, and check that it does.
/// `work` is scratch space. `None` if the flash does not take the data.
pub fn update_sector<F: Flash + ?Sized>(
    f: &mut F,
    offset: u32,
    new: &[u8; SECTOR],
    work: &mut [u8; SECTOR],
) -> Option<Update> {
    if offset as usize % SECTOR != 0 || offset.checked_add(SECTOR as u32)? > f.size() || !f.read(offset, work) {
        return None;
    }
    if new == work {
        return Some(Update::Same);
    }
    let fits = |old: &[u8; SECTOR]| old.iter().zip(new).all(|(&o, &n)| o & n == n);
    // A second attempt (with an erase) if the data did not stick.
    for attempt in 0..3 {
        let mut done = Update::Programmed;
        if attempt > 0 || !fits(work) {
            if !f.erase_sector(offset) {
                continue;
            }
            work.fill(0xFF);
            done = Update::Erased;
        }
        let mut ok = true;
        for (i, (n, o)) in new.chunks(PAGE).zip(work.chunks(PAGE)).enumerate() {
            if n != o {
                ok &= f.program(offset + (i * PAGE) as u32, n);
            }
        }
        if ok && f.read(offset, work) && new == work {
            return Some(done);
        }
    }
    None
}

/// Write any range of the region, sector by sector (read, change, update).
pub fn write_range<F: Flash + ?Sized>(
    f: &mut F,
    mut offset: u32,
    mut data: &[u8],
    new: &mut [u8; SECTOR],
    work: &mut [u8; SECTOR],
) -> bool {
    match offset.checked_add(data.len() as u32) {
        Some(end) if end <= f.size() => {}
        _ => return false,
    }
    while !data.is_empty() {
        let within = offset as usize % SECTOR;
        let base = offset - within as u32;
        let n = (SECTOR - within).min(data.len());
        if !f.read(base, new) {
            return false;
        }
        new[within..within + n].copy_from_slice(&data[..n]);
        if update_sector(f, base, new, work).is_none() {
            return false;
        }
        data = &data[n..];
        offset += n as u32;
    }
    true
}

/// Geometry of an empty volume, the same as in `tools/make_flashfs.py`:
/// an MBR, and from sector `PART_START` a FAT16 volume with 2 KB clusters
/// whose data area starts on a flash sector.
const PART_START: u32 = 32;
const CLUSTER_SECTORS: u32 = 4;
const ROOT_ENTRIES: u32 = 512;

/// Write an empty FAT16 volume (all files are lost). `size` is that of the
/// whole region; `false` if it cannot hold one or a write fails.
pub fn format(s: &mut dyn Storage, size: u32, serial: u32) -> bool {
    let Some(total) = (size / 512).checked_sub(PART_START) else { return false };
    let root_sectors = ROOT_ENTRIES * 32 / 512;
    let (mut fat_sectors, mut rsv, mut clusters) = (1, 1, 0);
    for _ in 0..10 {
        rsv = (1..=8).find(|r| (PART_START + r + 2 * fat_sectors + root_sectors) % 8 == 0).unwrap_or(1);
        clusters = total.saturating_sub(rsv + 2 * fat_sectors + root_sectors) / CLUSTER_SECTORS;
        let need = ((clusters + 2) * 2).div_ceil(512);
        if need == fat_sectors {
            break;
        }
        fat_sectors = need;
    }
    if !(4085..65525).contains(&clusters) || total >= 65536 {
        return false;
    }
    let base = PART_START * 512;
    let fats = base + rsv * 512;
    let end = fats + (2 * fat_sectors + root_sectors) * 512;
    // Start at the back, so that a broken-off format is not taken for a
    // volume.
    let zero = [0u8; 512];
    for o in (fats..end).step_by(512).rev() {
        if !s.write(o, &zero) {
            return false;
        }
    }
    let mut label = [0u8; 32];
    label[..11].copy_from_slice(b"X68K       ");
    label[11] = 0x08;
    let mut ok = s.write(fats + 2 * fat_sectors * 512, &label);
    for i in 0..2 {
        ok &= s.write(fats + i * fat_sectors * 512, &[0xF8, 0xFF, 0xFF, 0xFF]);
    }
    let mut bs = [0u8; 512];
    bs[0..11].copy_from_slice(b"\xEB\x3C\x90MSWIN4.1");
    bs[11..13].copy_from_slice(&512u16.to_le_bytes());
    bs[13] = CLUSTER_SECTORS as u8;
    bs[14..16].copy_from_slice(&(rsv as u16).to_le_bytes());
    bs[16] = 2;
    bs[17..19].copy_from_slice(&(ROOT_ENTRIES as u16).to_le_bytes());
    bs[19..21].copy_from_slice(&(total as u16).to_le_bytes());
    bs[21] = 0xF8;
    bs[22..24].copy_from_slice(&(fat_sectors as u16).to_le_bytes());
    bs[24..26].copy_from_slice(&32u16.to_le_bytes());
    bs[26..28].copy_from_slice(&2u16.to_le_bytes());
    bs[28..32].copy_from_slice(&PART_START.to_le_bytes());
    bs[36] = 0x80;
    bs[38] = 0x29;
    bs[39..43].copy_from_slice(&serial.to_le_bytes());
    bs[43..54].copy_from_slice(b"X68K       ");
    bs[54..62].copy_from_slice(b"FAT16   ");
    bs[510..512].copy_from_slice(&[0x55, 0xAA]);
    ok &= s.write(base, &bs);
    let mut mbr = [0u8; 512];
    mbr[450] = 0x04;
    mbr[454..458].copy_from_slice(&PART_START.to_le_bytes());
    mbr[458..462].copy_from_slice(&total.to_le_bytes());
    mbr[510..512].copy_from_slice(&[0x55, 0xAA]);
    ok && s.write(0, &mbr)
}

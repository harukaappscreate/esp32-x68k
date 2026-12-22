//! Floppy disk images (XDF, DIM).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::boxed::Box;
use alloc::vec::Vec;

/// Backing store of a disk image. Implemented by the host (a Vec in RAM,
/// a flash partition, a file...).
pub trait DiskImage {
    fn len(&self) -> usize;
    /// Read `buf.len()` bytes at `offset`. Returns false on failure.
    fn read(&mut self, offset: usize, buf: &mut [u8]) -> bool;
    /// Write `data` at `offset`. Returns false if not writable.
    fn write(&mut self, offset: usize, data: &[u8]) -> bool;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Bytes written that are lost at power off unless `save` is called.
    fn unsaved(&self) -> usize {
        0
    }
    /// Store what was written permanently. Returns false if that failed;
    /// nothing written is forgotten then.
    fn save(&mut self) -> bool {
        true
    }
}

impl DiskImage for Vec<u8> {
    fn len(&self) -> usize {
        Vec::len(self)
    }
    fn read(&mut self, offset: usize, buf: &mut [u8]) -> bool {
        match self.get(offset..offset + buf.len()) {
            Some(s) => {
                buf.copy_from_slice(s);
                true
            }
            None => false,
        }
    }
    fn write(&mut self, offset: usize, data: &[u8]) -> bool {
        match self.get_mut(offset..offset + data.len()) {
            Some(s) => {
                s.copy_from_slice(data);
                true
            }
            None => false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    pub cylinders: u8,
    pub heads: u8,
    pub sectors: u8,
    /// Sector size code N (2 = 512, 3 = 1024).
    pub n: u8,
    /// Offset of the first sector in the image.
    pub data_offset: usize,
}

impl Geometry {
    pub const XDF_2HD: Geometry = Geometry { cylinders: 77, heads: 2, sectors: 8, n: 3, data_offset: 0 };

    pub fn sector_size(&self) -> usize {
        128usize << self.n
    }
}

pub struct Floppy {
    pub image: Box<dyn DiskImage>,
    pub geom: Geometry,
    pub write_protect: bool,
}

impl Floppy {
    /// Detect the format from the size/header. XDF (1,261,568 bytes) and
    /// DIM (256-byte header) 2HD images are supported.
    pub fn new(mut image: Box<dyn DiskImage>, write_protect: bool) -> Option<Floppy> {
        let len = image.len();
        if len == 1_261_568 {
            return Some(Floppy { image, geom: Geometry::XDF_2HD, write_protect });
        }
        if len > 256 {
            let mut hdr = [0u8; 256];
            if image.read(0, &mut hdr) && hdr[0xAB..0xB8] == *b"DIFC HEADER  " {
                let geom = match hdr[0] {
                    0 => Geometry { cylinders: 77, heads: 2, sectors: 8, n: 3, data_offset: 256 },
                    1 => Geometry { cylinders: 80, heads: 2, sectors: 9, n: 3, data_offset: 256 },
                    2 => Geometry { cylinders: 80, heads: 2, sectors: 15, n: 2, data_offset: 256 },
                    3 => Geometry { cylinders: 80, heads: 2, sectors: 9, n: 3, data_offset: 256 },
                    9 => Geometry { cylinders: 80, heads: 2, sectors: 18, n: 2, data_offset: 256 },
                    _ => return None,
                };
                return Some(Floppy { image, geom, write_protect });
            }
        }
        // Fall back to XDF geometry for other sizes that are a whole number
        // of 2HD tracks.
        if len > 0 && len % (8 * 1024) == 0 {
            return Some(Floppy { image, geom: Geometry::XDF_2HD, write_protect });
        }
        None
    }

    /// Image offset of sector C/H/R/N, if it exists.
    pub fn sector_offset(&self, c: u8, h: u8, r: u8, n: u8) -> Option<usize> {
        let g = &self.geom;
        if c >= g.cylinders || h >= g.heads || r == 0 || r > g.sectors || n != g.n {
            return None;
        }
        let lba = ((c as usize * g.heads as usize + h as usize) * g.sectors as usize) + (r as usize - 1);
        let off = g.data_offset + lba * g.sector_size();
        if off + g.sector_size() > self.image.len() {
            return None;
        }
        Some(off)
    }
}

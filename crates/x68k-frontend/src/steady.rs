//! A steady picture for a slow panel.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Drawing a picture on the panel takes the second core as long as several
//! frames of the X68000. Most games change little in that time. But a program
//! that draws one page while it shows the other one swaps them meanwhile, and
//! empties the page that is just being read: the panel flickers. `Steady`
//! notices such programs and copies what is on the screen, which takes only a
//! part of a frame. The panel is then drawn from the copy.

use alloc::boxed::Box;
use alloc::vec;
use x68k_core::bus::{Written, GVRAM_SIZE, TVRAM_SIZE};
use x68k_core::render::{self, VideoState};

/// Largest screen that is copied, in dots. Beyond that it would take longer
/// than a frame.
const MOST_DOTS: u32 = 256 * 256;
/// A program that has not swapped pages for so long does not do it any more.
const REMEMBER_MS: u32 = 3000;
/// Lines between two calls of `tick`: graphics (256 bytes each), text (33
/// bytes each). The sound's packets for the USB are due every millisecond,
/// and 1 KB takes about 0.1 ms.
const LINES: u32 = 8;
const TEXT_LINES: u32 = 64;

pub struct Steady {
    gvram: Box<[u8]>,
    /// Blocks of 256 bytes in `gvram` that hold only 0, one bit each.
    zeros: [u32; 64],
    tvram: Box<[u8]>,
    /// Which pages were on, and their scroll registers.
    last: Option<(u16, [u16; 8])>,
    swapped: Option<u32>,
}

impl Default for Steady {
    fn default() -> Self {
        Self::new()
    }
}

impl Steady {
    pub fn new() -> Self {
        Steady { gvram: vec![0; GVRAM_SIZE].into(), zeros: [!0; 64], tvram: vec![0; TVRAM_SIZE].into(), last: None, swapped: None }
    }

    /// Look at the registers of the next picture. `true` if the program swaps
    /// pages, so that the picture should be copied.
    pub fn look(&mut self, video: &VideoState, ms: u32) -> bool {
        let pages = video.vc_r2 & 0x1F;
        let mut scroll = [0; 8];
        scroll.copy_from_slice(&video.crtc_regs[12..20]);
        if let Some((old_pages, old_scroll)) = self.last {
            // Another page, or another part of the same one.
            let jump = |(a, b): (&u16, &u16)| (150..=512 - 150).contains(&(a.wrapping_sub(*b) & 511));
            if pages != old_pages && pages != 0 && old_pages != 0 || scroll.iter().zip(&old_scroll).any(jump) {
                self.swapped = Some(ms);
            }
        }
        self.last = Some((pages, scroll));
        let mode = (video.crtc_regs[20] >> 8) & 7;
        mode < 4
            && video.screen_w * video.screen_h <= MOST_DOTS
            && self.swapped.is_some_and(|t| ms.wrapping_sub(t) < REMEMBER_MS)
    }

    /// Copy what the registers in `video` put on the screen. `tick` is called
    /// now and then. `written`: what is known about the blocks of the memories
    /// (`Written::as_ptr`); parts that are empty need no copying.
    ///
    /// # Safety
    /// `gvram` and `tvram` must point to `GVRAM_SIZE` and `TVRAM_SIZE` valid
    /// bytes, `written` to `Written::BLOCKS`. The X68000 may be writing to
    /// them.
    pub unsafe fn copy(
        &mut self,
        video: &VideoState,
        gvram: *const u8,
        tvram: *const u8,
        written: *const u8,
        mut tick: impl FnMut(),
    ) {
        let (w, h) = (video.screen_w as usize, video.screen_h);
        let r = &video.crtc_regs;
        let shown = render::memories_shown(r[20], video.vc_r2);
        // Pages as (half of the memory, number of its scroll registers).
        let mode = (r[20] >> 8) & 3;
        let pages: &[(usize, usize)] = match mode {
            0 => &[(0, 0), (0, 1), (1, 2), (1, 3)],
            1 => &[(0, 0), (1, 2)],
            _ => &[(0, 0), (1, 0)],
        };
        for (page, &(half, k)) in pages.iter().enumerate() {
            if !shown[half] || mode == 0 && video.vc_r2 >> page & 1 == 0 {
                continue;
            }
            let (sx, sy) = (r[12 + 2 * k] as usize & 511, r[13 + 2 * k] as u32);
            for y in 0..h {
                let row = (half << 18) + (((y + sy) & 511) * 512) as usize;
                let first = w.min(512 - sx);
                for (at, n) in [(row + sx, first), (row, (w - first).min(512))] {
                    // By blocks of 256 bytes, or what is needed of them.
                    let mut from = at;
                    while from < at + n {
                        let block = from >> 8 & (Written::TVRAM - 1);
                        let to = ((block + 1) << 8).min(at + n);
                        let (zeros, bit) = (&mut self.zeros[block / 32], 1 << (block % 32));
                        // SAFETY: `block` is one of `Written::BLOCKS`.
                        if Written::all_zero(unsafe { written.add(block).read_volatile() }) {
                            if *zeros & bit == 0 {
                                self.gvram[block << 8..][..256].fill(0);
                                *zeros |= bit;
                            }
                        } else {
                            *zeros &= !bit;
                            unsafe { keep(gvram, &mut self.gvram, from, to - from) };
                        }
                        from = to;
                    }
                }
                if y % LINES == LINES - 1 {
                    tick();
                }
            }
        }
        if shown[2] {
            let (sx, sy) = ((r[10] as usize & 1023) >> 3, r[11] as u32);
            // One byte more: the first dot need not be the first of a byte.
            let n = w / 8 + 1;
            let first = n.min(128 - sx);
            for plane in 0..4 {
                for y in 0..h {
                    let row = plane * 0x20000 + (((y + sy) & 1023) * 128) as usize;
                    unsafe {
                        keep(tvram, &mut self.tvram, row + sx, first);
                        keep(tvram, &mut self.tvram, row, (n - first).min(128));
                    }
                    if y % TEXT_LINES == TEXT_LINES - 1 {
                        tick();
                    }
                }
            }
        }
    }

    pub fn gvram(&self) -> *const u8 {
        self.gvram.as_ptr()
    }

    pub fn tvram(&self) -> *const u8 {
        self.tvram.as_ptr()
    }
}

/// Copy a part of the memory to the same place.
unsafe fn keep(from: *const u8, to: &mut [u8], at: usize, n: usize) {
    let to = &mut to[at..at + n];
    unsafe { core::ptr::copy_nonoverlapping(from.add(at), to.as_mut_ptr(), n) };
}

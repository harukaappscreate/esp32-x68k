//! MSM6258 OKI ADPCM decoder and event-driven DMAC channel 3 scheduler.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! On the X68000, the MSM6258 is fed bytes from DMAC channel 3 (OCR = dev<-mem,
//! external request). Each byte carries two 4-bit ADPCM nibbles, LSB first.
//! Sample clock comes from OPM CT1 (0 = 8 MHz, 1 = 4 MHz) divided by PPI
//! port C bits 3..2 (0 = 1024, 1 = 768, 2/3 = 512).

use crate::fdc::{Dma, DmaPort};
use alloc::vec::Vec;

const CPU_HZ: u64 = 10_000_000;

/// Standard OKI ADPCM step size table (49 entries).
const STEP_TABLE: [i32; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307,
    337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411,
    1552,
];

/// Step index delta indexed by 3-bit magnitude (0..7).
const INDEX_SHIFT: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// Exact CPU cycles (at 10 MHz) per ADPCM sample.
///
/// - `ct1 == false` (8 MHz): div 1024 => 1280, div 768 => 960, div 512 => 640
/// - `ct1 == true`  (4 MHz): div 1024 => 2560, div 768 => 1920, div 512 => 1280
#[inline]
pub fn cycles_per_sample(ct1: bool, rate: u8) -> u64 {
    let div: u64 = match rate & 3 {
        0 => 1024,
        1 => 768,
        _ => 512,
    };
    let clk_mhz: u64 = if ct1 { 4 } else { 8 };
    // div * (10 MHz / clk_mhz) = exact integer for all valid pairs.
    let _ = CPU_HZ;
    div * 10 / clk_mhz
}

#[derive(Clone)]
pub struct Adpcm {
    pub playing: bool,
    pub data: u8,
    signal: i32,
    step_idx: i32,
    next_byte_at: u64,
    pub bytes_played: u64,
    pub audio_enabled: bool,
    /// Timestamped stereo PCM samples produced by the decoder (`(cycle, l, r)`).
    pub pcm_events: Vec<(u64, i16, i16)>,
}

impl Adpcm {
    pub fn new() -> Self {
        Adpcm {
            playing: false,
            data: 0x80,
            signal: 0,
            step_idx: 0,
            next_byte_at: 0,
            bytes_played: 0,
            audio_enabled: false,
            pcm_events: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.playing = false;
        self.signal = 0;
        self.step_idx = 0;
        self.next_byte_at = 0;
        self.pcm_events.clear();
    }

    #[inline]
    fn reset_decoder(&mut self) {
        self.signal = 0;
        self.step_idx = 0;
    }

    #[inline(always)]
    pub fn is_due(&self, now: u64) -> bool {
        self.playing && now >= self.next_byte_at
    }

    #[inline]
    pub fn set_next_byte_at(&mut self, now: u64) {
        self.next_byte_at = now;
    }

    #[inline]
    fn decode_nibble(&mut self, nibble: u8) -> i16 {
        let step = STEP_TABLE[self.step_idx as usize];
        let mut delta = step >> 3;
        if nibble & 1 != 0 {
            delta += step >> 2;
        }
        if nibble & 2 != 0 {
            delta += step >> 1;
        }
        if nibble & 4 != 0 {
            delta += step;
        }
        if nibble & 8 != 0 {
            self.signal -= delta;
        } else {
            self.signal += delta;
        }
        self.signal = self.signal.clamp(-2048, 2047);
        self.step_idx = (self.step_idx + INDEX_SHIFT[(nibble & 7) as usize]).clamp(0, 48);
        // Scale 12-bit signed (-2048..2047) to comfortable 16-bit mix level.
        (self.signal * 12) as i16
    }

    /// Time when the current DMAC ch3 block will finish (wakes up once per
    /// DMA block instead of once per sample).
    pub fn next_event(&self, dma_active: bool, mtc: u16, ct1: bool, rate: u8) -> u64 {
        if !self.playing || !dma_active {
            return u64::MAX;
        }
        let cpb = cycles_per_sample(ct1, rate) * 2;
        let rem = if mtc == 0 { 65536u64 } else { mtc as u64 };
        self.next_byte_at.saturating_add((rem - 1) * cpb)
    }

    /// Pull due ADPCM bytes from DMAC channel 3 up to `now` and decode them.
    pub fn advance(&mut self, now: u64, ct1: bool, rate: u8, pan: u8, dma: &mut dyn DmaPort) {
        if !self.playing {
            return;
        }
        let cps = cycles_per_sample(ct1, rate);
        let cpb = cps * 2;
        // PPI port C active-LOW enables: bit 1 = left off, bit 0 = right off.
        let left_on = (pan & 2) == 0;
        let right_on = (pan & 1) == 0;
        // Guard against runaway catch-up after a huge pause.
        if now > self.next_byte_at.saturating_add(cpb * 131_072) {
            self.next_byte_at = now;
        }
        while self.playing && self.next_byte_at <= now {
            let (byte, status) = dma.get();
            if status == Dma::Stop {
                // Keep `next_byte_at` caught up so re-starting DMA doesn't burst old bytes.
                self.next_byte_at = now.saturating_add(cpb);
                break;
            }
            self.data = byte;
            self.bytes_played += 1;
            let t0 = self.next_byte_at;
            let t1 = t0 + cps;
            let s0 = self.decode_nibble(byte & 0x0F);
            let s1 = self.decode_nibble((byte >> 4) & 0x0F);
            if self.audio_enabled && (left_on || right_on) {
                self.pcm_events.push((t0, if left_on { s0 } else { 0 }, if right_on { s0 } else { 0 }));
                self.pcm_events.push((t1, if left_on { s1 } else { 0 }, if right_on { s1 } else { 0 }));
            }
            self.next_byte_at = t0 + cpb;
            if status == Dma::Tc {
                break;
            }
        }
    }

    pub fn read(&self, reg: u32) -> u8 {
        match reg {
            0 => {
                if self.playing {
                    0x40
                } else {
                    0xC0
                }
            }
            _ => self.data,
        }
    }

    pub fn write(&mut self, reg: u32, v: u8, now: u64) {
        match reg {
            0 => {
                if v & 1 != 0 {
                    self.playing = false;
                    self.reset_decoder();
                } else if v & 2 != 0 {
                    self.playing = true;
                    self.reset_decoder();
                    self.next_byte_at = now;
                }
            }
            _ => self.data = v,
        }
    }
}

impl Default for Adpcm {
    fn default() -> Self {
        Self::new()
    }
}

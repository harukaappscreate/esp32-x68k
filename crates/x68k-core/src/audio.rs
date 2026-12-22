//! Unified stereo audio mixer combining YM2151 (OPM) FM and MSM6258 ADPCM.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::opm::{OpmSynth, BLOCK};
use alloc::collections::VecDeque;
use alloc::vec::Vec;

const CPU_HZ: u64 = 10_000_000;

pub struct AudioMixer {
    sample_rate: u32,
    pub opm: OpmSynth,
    last_cycle: u64,
    cycle_rem: u64,
    adpcm_hold_l: i32,
    adpcm_hold_r: i32,
    /// Gentle 1-pole low-pass state for smoothing 7.8..15.6 kHz ADPCM at 48 kHz.
    adpcm_lp_l: i32,
    adpcm_lp_r: i32,
}

impl AudioMixer {
    pub fn new(sample_rate: u32, start_cycle: u64) -> Self {
        AudioMixer {
            sample_rate,
            opm: OpmSynth::new(sample_rate),
            last_cycle: start_cycle,
            cycle_rem: 0,
            adpcm_hold_l: 0,
            adpcm_hold_r: 0,
            adpcm_lp_l: 0,
            adpcm_lp_r: 0,
        }
    }

    /// Mix `out.len() / 2` samples, at most `BLOCK`: the sound chip's, and what
    /// `next` gives for the ADPCM (left and right).
    #[inline(always)]
    fn mix(&mut self, l: &[i32], r: &[i32], out: &mut [i16], mut next: impl FnMut(&mut Self, usize)) {
        for (i, o) in out.chunks_exact_mut(2).enumerate() {
            next(self, i);
            // 1-pole low-pass: y += (x - y) / 4 (gentle anti-imaging filter).
            self.adpcm_lp_l += (self.adpcm_hold_l - self.adpcm_lp_l) >> 2;
            self.adpcm_lp_r += (self.adpcm_hold_r - self.adpcm_lp_r) >> 2;
            o[0] = (l[i & (BLOCK - 1)] + self.adpcm_lp_l).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            o[1] = (r[i & (BLOCK - 1)] + self.adpcm_lp_r).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn sync_opm_state(&mut self, regs: &[u8; 256]) {
        self.opm.load_regs(regs);
    }

    /// Render interleaved stereo `i16` samples from `last_cycle` up to `now`,
    /// applying timestamped OPM and ADPCM events in order and draining both queues.
    pub fn render_until(
        &mut self,
        now: u64,
        opm_events: &mut Vec<(u64, u8, u8)>,
        adpcm_events: &mut Vec<(u64, i16, i16)>,
        out: &mut Vec<i16>,
    ) {
        let mut opm: VecDeque<_> = core::mem::take(opm_events).into();
        let mut adpcm: VecDeque<_> = core::mem::take(adpcm_events).into();
        if now > self.last_cycle {
            let mut chunk = [0; BLOCK * 2];
            loop {
                let n = self.render_chunk(now, BLOCK, &mut opm, &mut adpcm, &mut chunk);
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&chunk[..n * 2]);
            }
            for (_, addr, val) in opm.drain(..) {
                self.opm.write_reg(addr, val);
            }
            if let Some((_, l, r)) = adpcm.drain(..).next_back() {
                self.adpcm_hold_l = l as i32;
                self.adpcm_hold_r = r as i32;
            }
        }
        // Give the memory back for the next events.
        *opm_events = opm.into();
        *adpcm_events = adpcm.into();
        opm_events.clear();
        adpcm_events.clear();
    }

    /// Current emulated cycle position of the mixer.
    pub fn last_cycle(&self) -> u64 {
        self.last_cycle
    }

    /// Render at most `max_frames` (and `BLOCK`) stereo `i16` sample frames up
    /// to `target_cycle` into `out[..n * 2]`, returning the number of stereo frames written.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn render_chunk(
        &mut self,
        target_cycle: u64,
        max_frames: usize,
        opm_events: &mut VecDeque<(u64, u8, u8)>,
        adpcm_events: &mut VecDeque<(u64, i16, i16)>,
        out: &mut [i16],
    ) -> usize {
        if target_cycle <= self.last_cycle {
            return 0;
        }
        let delta = target_cycle - self.last_cycle;
        let sr = self.sample_rate as u64;
        let total = delta.saturating_mul(sr).saturating_add(self.cycle_rem);
        let avail = (total / CPU_HZ) as usize;
        if avail == 0 {
            while let Some(&(cyc, addr, val)) = opm_events.front() {
                if cyc <= target_cycle {
                    self.opm.write_reg(addr, val);
                    opm_events.pop_front();
                } else {
                    break;
                }
            }
            while let Some(&(cyc, l, r)) = adpcm_events.front() {
                if cyc <= target_cycle {
                    self.adpcm_hold_l = l as i32;
                    self.adpcm_hold_r = r as i32;
                    adpcm_events.pop_front();
                } else {
                    break;
                }
            }
            self.cycle_rem = total % CPU_HZ;
            self.last_cycle = target_cycle;
            return 0;
        }

        let n = avail.min(max_frames).min(out.len() / 2).min(BLOCK);
        if n == 0 {
            return 0;
        }

        let base_cycle = self.last_cycle;
        let cyc_step = CPU_HZ / sr;
        let cyc_mod = CPU_HZ % sr;
        let init_num = CPU_HZ - self.cycle_rem;

        // The sound chip first: as many samples in one go as there are up to
        // the next change of its registers. Times count from `base_cycle`.
        let since = |cyc: u64| cyc.saturating_sub(base_cycle).min(u32::MAX as u64) as u32;
        let (step, rem_step, rate) = (cyc_step as u32, cyc_mod as u32, self.sample_rate);
        let first = ((init_num / sr) as u32, (init_num % sr) as u32);
        let after = |(at, rem): (u32, u32)| {
            let rem = rem + rem_step;
            if rem >= rate { (at + step + 1, rem - rate) } else { (at + step, rem) }
        };
        let (mut l, mut r) = ([0i32; BLOCK], [0i32; BLOCK]);
        let mut time = first;
        let mut i = 0;
        while i < n {
            let mut next = u32::MAX;
            while let Some(&(cyc, addr, val)) = opm_events.front() {
                next = since(cyc);
                if next > time.0 {
                    break;
                }
                self.opm.write_reg(addr, val);
                opm_events.pop_front();
                next = u32::MAX;
            }
            let start = i;
            while i < n && (next > time.0 || next == u32::MAX) {
                i += 1;
                time = after(time);
            }
            self.opm.run(&mut l[start..i], &mut r[start..i]);
        }
        let mut time = first;
        self.mix(&l, &r, &mut out[..n * 2], |s, _| {
            while let Some(&(cyc, l, r)) = adpcm_events.front() {
                if since(cyc) > time.0 {
                    break;
                }
                s.adpcm_hold_l = l as i32;
                s.adpcm_hold_r = r as i32;
                adpcm_events.pop_front();
            }
            time = after(time);
        });

        if n == avail {
            while let Some(&(cyc, addr, val)) = opm_events.front() {
                if cyc <= target_cycle {
                    self.opm.write_reg(addr, val);
                    opm_events.pop_front();
                } else {
                    break;
                }
            }
            while let Some(&(cyc, l, r)) = adpcm_events.front() {
                if cyc <= target_cycle {
                    self.adpcm_hold_l = l as i32;
                    self.adpcm_hold_r = r as i32;
                    adpcm_events.pop_front();
                } else {
                    break;
                }
            }
            self.cycle_rem = total % CPU_HZ;
            self.last_cycle = target_cycle;
        } else {
            let need = (n as u64).saturating_mul(CPU_HZ) - self.cycle_rem;
            let d = (need + sr - 1) / sr;
            self.last_cycle = base_cycle + d;
            self.cycle_rem = d * sr - need;
        }
        n
    }

    /// Fast-forward mixer register/ADPCM state up to `target_cycle` without synthesizing samples.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn skip_until(
        &mut self,
        target_cycle: u64,
        opm_events: &mut VecDeque<(u64, u8, u8)>,
        adpcm_events: &mut VecDeque<(u64, i16, i16)>,
    ) {
        while let Some(&(cyc, addr, val)) = opm_events.front() {
            if cyc <= target_cycle {
                self.opm.write_reg(addr, val);
                opm_events.pop_front();
            } else {
                break;
            }
        }
        while let Some(&(cyc, l, r)) = adpcm_events.front() {
            if cyc <= target_cycle {
                self.adpcm_hold_l = l as i32;
                self.adpcm_hold_r = r as i32;
                self.adpcm_lp_l = 0;
                self.adpcm_lp_r = 0;
                adpcm_events.pop_front();
            } else {
                break;
            }
        }
        if target_cycle > self.last_cycle {
            self.last_cycle = target_cycle;
            self.cycle_rem = 0;
        }
    }

    /// Synthesize `frames` stereo `i16` frames continuously from current OPM state
    /// without advancing `last_cycle` or `cycle_rem`. ADPCM hold decays smoothly
    /// toward zero to avoid DC clicks when emulation briefly lags behind real time.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn render_free_run(&mut self, frames: usize, out: &mut [i16]) -> usize {
        let n = frames.min(out.len() / 2).min(BLOCK);
        let (mut l, mut r) = ([0i32; BLOCK], [0i32; BLOCK]);
        self.opm.run(&mut l[..n], &mut r[..n]);
        self.mix(&l, &r, &mut out[..n * 2], |s, _| {
            s.adpcm_hold_l -= s.adpcm_hold_l >> 7;
            s.adpcm_hold_r -= s.adpcm_hold_r >> 7;
        });
        n
    }
}

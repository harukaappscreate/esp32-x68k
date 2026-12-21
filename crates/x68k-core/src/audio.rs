//! Unified stereo audio mixer combining YM2151 (OPM) FM and MSM6258 ADPCM.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::opm::OpmSynth;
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
        if now <= self.last_cycle {
            opm_events.clear();
            adpcm_events.clear();
            return;
        }
        let delta = now - self.last_cycle;
        let sr = self.sample_rate as u64;
        let total = delta.saturating_mul(sr).saturating_add(self.cycle_rem);
        let n_samples = total / CPU_HZ;
        let mut opm_idx = 0usize;
        let mut adpcm_idx = 0usize;
        let base_cycle = self.last_cycle;

        let cyc_step = CPU_HZ / sr;
        let cyc_mod = CPU_HZ % sr;
        let init_num = CPU_HZ - self.cycle_rem;
        let mut sample_cyc = base_cycle + init_num / sr;
        let mut cyc_rem = init_num % sr;

        out.reserve(n_samples as usize * 2);
        for _ in 0..n_samples {
            while opm_idx < opm_events.len() && opm_events[opm_idx].0 <= sample_cyc {
                let (_, addr, val) = opm_events[opm_idx];
                self.opm.write_reg(addr, val);
                opm_idx += 1;
            }
            while adpcm_idx < adpcm_events.len() && adpcm_events[adpcm_idx].0 <= sample_cyc {
                let (_, l, r) = adpcm_events[adpcm_idx];
                self.adpcm_hold_l = l as i32;
                self.adpcm_hold_r = r as i32;
                adpcm_idx += 1;
            }
            let (fm_l, fm_r) = self.opm.next_sample();
            // 1-pole low-pass: y += (x - y) / 4 (gentle anti-imaging filter).
            self.adpcm_lp_l += (self.adpcm_hold_l - self.adpcm_lp_l) >> 2;
            self.adpcm_lp_r += (self.adpcm_hold_r - self.adpcm_lp_r) >> 2;
            let mix_l = (fm_l + self.adpcm_lp_l).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            let mix_r = (fm_r + self.adpcm_lp_r).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            out.push(mix_l);
            out.push(mix_r);

            sample_cyc += cyc_step;
            cyc_rem += cyc_mod;
            if cyc_rem >= sr {
                cyc_rem -= sr;
                sample_cyc += 1;
            }
        }

        // Flush any remaining events that landed right at `now`.
        while opm_idx < opm_events.len() {
            let (_, addr, val) = opm_events[opm_idx];
            self.opm.write_reg(addr, val);
            opm_idx += 1;
        }
        while adpcm_idx < adpcm_events.len() {
            let (_, l, r) = adpcm_events[adpcm_idx];
            self.adpcm_hold_l = l as i32;
            self.adpcm_hold_r = r as i32;
            adpcm_idx += 1;
        }
        opm_events.clear();
        adpcm_events.clear();

        self.cycle_rem = total % CPU_HZ;
        self.last_cycle = now;
    }

    /// Current emulated cycle position of the mixer.
    pub fn last_cycle(&self) -> u64 {
        self.last_cycle
    }

    /// Render at most `max_frames` stereo `i16` sample frames up to `target_cycle`
    /// into `out[..n * 2]`, returning the number of stereo frames written.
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

        let n = avail.min(max_frames).min(out.len() / 2);
        if n == 0 {
            return 0;
        }

        let base_cycle = self.last_cycle;
        let cyc_step = CPU_HZ / sr;
        let cyc_mod = CPU_HZ % sr;
        let init_num = CPU_HZ - self.cycle_rem;
        let mut sample_cyc = base_cycle + init_num / sr;
        let mut cyc_rem = init_num % sr;

        for i in 0..n {
            while let Some(&(cyc, addr, val)) = opm_events.front() {
                if cyc <= sample_cyc {
                    self.opm.write_reg(addr, val);
                    opm_events.pop_front();
                } else {
                    break;
                }
            }
            while let Some(&(cyc, l, r)) = adpcm_events.front() {
                if cyc <= sample_cyc {
                    self.adpcm_hold_l = l as i32;
                    self.adpcm_hold_r = r as i32;
                    adpcm_events.pop_front();
                } else {
                    break;
                }
            }
            let (fm_l, fm_r) = self.opm.next_sample();
            self.adpcm_lp_l += (self.adpcm_hold_l - self.adpcm_lp_l) >> 2;
            self.adpcm_lp_r += (self.adpcm_hold_r - self.adpcm_lp_r) >> 2;
            let mix_l = (fm_l + self.adpcm_lp_l).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            let mix_r = (fm_r + self.adpcm_lp_r).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            out[i * 2] = mix_l;
            out[i * 2 + 1] = mix_r;

            sample_cyc += cyc_step;
            cyc_rem += cyc_mod;
            if cyc_rem >= sr {
                cyc_rem -= sr;
                sample_cyc += 1;
            }
        }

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
        let n = frames.min(out.len() / 2);
        for i in 0..n {
            let (fm_l, fm_r) = self.opm.next_sample();
            self.adpcm_hold_l -= self.adpcm_hold_l >> 7;
            self.adpcm_hold_r -= self.adpcm_hold_r >> 7;
            self.adpcm_lp_l += (self.adpcm_hold_l - self.adpcm_lp_l) >> 2;
            self.adpcm_lp_r += (self.adpcm_hold_r - self.adpcm_lp_r) >> 2;
            out[i * 2] = (fm_l + self.adpcm_lp_l).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            out[i * 2 + 1] = (fm_r + self.adpcm_lp_r).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        }
        n
    }
}

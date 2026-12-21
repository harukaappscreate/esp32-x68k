//! The machine: CPU + bus + the event loop.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::audio::AudioMixer;
use crate::bus::X68kBus;
use crate::disk::{DiskImage, Floppy};
use crate::rtc::DateTime;
use alloc::boxed::Box;
use alloc::vec::Vec;
use m68k::Cpu;

/// CPU clock in Hz (X68000 / ACE / EXPERT / PRO / SUPER).
pub const CPU_HZ: u64 = 10_000_000;

#[derive(Clone, Copy)]
pub struct Config {
    /// Main memory size in bytes (1 MB or 2 MB for the original models).
    pub ram_size: u32,
    /// Date the RTC starts from.
    pub date: DateTime,
}

impl Default for Config {
    fn default() -> Self {
        Config { ram_size: 2 * 1024 * 1024, date: DateTime::DEFAULT }
    }
}

#[repr(C)]
pub struct Machine {
    pub cpu: Cpu,
    pub bus: X68kBus,
    pub audio: Option<Box<AudioMixer>>,
}

impl Machine {
    /// `iplrom` is the 128 KB IPL-ROM image ($FE0000-$FFFFFF). `cgrom` is
    /// the 768 KB font ROM (or a substitute); it may be omitted.
    pub fn new(cfg: Config, iplrom: &[u8], cgrom: Option<&[u8]>) -> Self {
        let bus = X68kBus::new(cfg.ram_size, iplrom, cgrom, cfg.date);
        let mut m = Machine { cpu: Cpu::new(), bus, audio: None };
        m.reset();
        m
    }

    /// Enable YM2151 FM + MSM6258 ADPCM audio synthesis at `sample_rate` Hz.
    pub fn enable_audio(&mut self, sample_rate: u32) {
        let mut mixer = AudioMixer::new(sample_rate, self.cpu.cycles);
        mixer.sync_opm_state(&self.bus.opm.regs);
        self.bus.opm.audio_enabled = true;
        self.bus.opm.reg_events.clear();
        self.bus.adpcm.audio_enabled = true;
        self.bus.adpcm.pcm_events.clear();
        self.audio = Some(Box::new(mixer));
    }

    /// Generate stereo `i16` samples up to the current CPU cycle count.
    pub fn render_audio(&mut self, out: &mut Vec<i16>) {
        if let Some(mixer) = self.audio.as_deref_mut() {
            let now = self.cpu.cycles;
            self.bus.sync_adpcm(now);
            mixer.render_until(now, &mut self.bus.opm.reg_events, &mut self.bus.adpcm.pcm_events, out);
        }
    }

    /// Power-on / reset switch.
    pub fn reset(&mut self) {
        self.bus.reset();
        self.bus.adpcm.reset();
        self.cpu.reset(&mut self.bus);
        if let Some(mixer) = self.audio.as_deref_mut() {
            let sr = mixer.sample_rate();
            *mixer = AudioMixer::new(sr, self.cpu.cycles);
        }
    }

    pub fn insert_floppy(&mut self, drive: usize, image: Box<dyn DiskImage>, write_protect: bool) -> bool {
        match Floppy::new(image, write_protect) {
            Some(f) => {
                self.bus.fdc.insert(drive & 3, f);
                self.bus.update_irq();
                true
            }
            None => false,
        }
    }

    pub fn eject_floppy(&mut self, drive: usize) -> Option<Box<dyn DiskImage>> {
        let f = self.bus.fdc.eject(drive & 3);
        self.bus.update_irq();
        f.map(|f| f.image)
    }

    /// Key event (X68000 scan code).
    pub fn key(&mut self, code: u8, pressed: bool) {
        self.bus.keyboard.key(code, pressed);
        self.bus.slice_limit = 0;
    }

    /// Run until the CPU cycle count reaches `target`.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn run_until(&mut self, target: u64) {
        loop {
            let now = self.cpu.cycles;
            if now >= target {
                return;
            }
            self.bus.process_events(now);
            self.cpu.set_ipl(self.bus.ipl);
            let next = self.bus.next_event().min(target).max(now + 1);
            self.cpu.run(&mut self.bus, next);
        }
    }

    /// Run until the start of the next vertical blanking (one frame), or at
    /// most `max_cycles`. Returns true if a frame was completed.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn run_frame(&mut self, max_cycles: u64) -> bool {
        self.bus.frame_ready = false;
        let limit = self.cpu.cycles + max_cycles;
        while !self.bus.frame_ready && self.cpu.cycles < limit {
            let step = self.bus.next_event().saturating_sub(self.cpu.cycles).clamp(1, 1_000_000);
            self.run_until((self.cpu.cycles + step).min(limit));
        }
        self.bus.frame_ready
    }

    /// Execute exactly one instruction (or exception), processing device
    /// events first. Slow; for debugging and tracing.
    pub fn step(&mut self) -> u32 {
        let now = self.cpu.cycles;
        self.bus.process_events(now);
        self.cpu.set_ipl(self.bus.ipl);
        self.bus.slice_base = now;
        self.bus.now = now;
        self.cpu.step(&mut self.bus)
    }

    pub fn cycles(&self) -> u64 {
        self.cpu.cycles
    }

    /// Non-destructive empty-CPU floor probe mirroring `run_frame` / `run_until`,
    /// returning `(cycles_delta, wakeups_delta)` over `frames` frames.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn bench_empty_cpu<const STEP: u64>(&mut self, frames: u32) -> (u64, u64) {
        let saved_cpu = self.cpu.clone();
        let saved_crtc = self.bus.crtc.clone();
        let saved_mfp = self.bus.mfp.clone();
        let saved_opm = self.bus.opm.clone();
        let saved_adpcm = self.bus.adpcm.clone();
        let saved_keyboard = self.bus.keyboard.clone();
        let saved_ioc = self.bus.ioc.clone();
        let saved_now = self.bus.now;
        let saved_slice_base = self.bus.slice_base;
        let saved_slice_limit = self.bus.slice_limit;
        let saved_ipl = self.bus.ipl;
        let saved_frame_ready = self.bus.frame_ready;
        let saved_wakeups = self.bus.stats.event_wakeups;

        let c0 = self.cpu.cycles;
        let w0 = self.bus.stats.event_wakeups;
        for _ in 0..frames {
            self.bus.frame_ready = false;
            let limit = self.cpu.cycles + 2_000_000;
            while !self.bus.frame_ready && self.cpu.cycles < limit {
                let step = self.bus.next_event().saturating_sub(self.cpu.cycles).clamp(1, 1_000_000);
                let target = (self.cpu.cycles + step).min(limit);
                loop {
                    let now = self.cpu.cycles;
                    if now >= target {
                        break;
                    }
                    self.bus.process_events(now);
                    self.cpu.set_ipl(self.bus.ipl);
                    let next = self.bus.next_event().min(target).max(now + 1);
                    self.cpu.run_empty::<STEP, _>(&mut self.bus, next);
                }
            }
        }
        let res = (self.cpu.cycles - c0, self.bus.stats.event_wakeups - w0);

        self.cpu = saved_cpu;
        self.bus.crtc = saved_crtc;
        self.bus.mfp = saved_mfp;
        self.bus.opm = saved_opm;
        self.bus.adpcm = saved_adpcm;
        self.bus.keyboard = saved_keyboard;
        self.bus.ioc = saved_ioc;
        self.bus.now = saved_now;
        self.bus.slice_base = saved_slice_base;
        self.bus.slice_limit = saved_slice_limit;
        self.bus.ipl = saved_ipl;
        self.bus.frame_ready = saved_frame_ready;
        self.bus.stats.event_wakeups = saved_wakeups;
        res
    }
}

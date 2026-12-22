//! X68000 emulator firmware for the ESP32-S3 (N16R8) with an ILI9341.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! - Display: ILI9341 on SPI2 (SCK 41, MOSI 42, DC 2, RESET 1, CS 3).
//! - Keyboard: a terminal on the PC, through the native USB port
//!   (USB-Serial-JTAG, a CDC serial device).
//! - ROMs and floppy images: FAT16 volume in the "x68k" flash partition,
//!   which a computer can fill in USB drive mode (see `drive`).
//! - Logs: the native USB port when a host is attached, otherwise UART0.
//!   The start-up log is also kept in RAM and shown again when the terminal
//!   sends its first key, and with Ctrl+] s.
//!
//! Start-up progress is shown on the panel: it turns blue, then one green
//! square per finished step (see `Step`). A step that fails gets a red square
//! and the error is repeated on the terminal. Without ROM files the board
//! becomes a USB drive instead.

#![no_std]
#![no_main]

extern crate alloc;

mod display;
mod drive;
mod messages;
mod storage;
mod trace;
mod usb_composite;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use critical_section::Mutex;
use display::Lcd;
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::main;
use esp_hal::psram::{FlashFreq, Psram, PsramConfig, PsramMode, SpiRamFreq};
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::spi::Mode;
use esp_hal::system::{reset_reason, CpuControl, Stack};
use esp_hal::time::{Duration, Instant, Rate};
use esp_hal::usb::otg::Usb;
use esp_hal::{dma_rx_buffer, dma_tx_buffer};
use esp_println::Printer;
use esp_storage::FlashStorage;
use log::{debug, error, info};
use x68k_core::audio::AudioMixer;
use x68k_core::disk::Floppy;
use x68k_core::{render, render::VideoState, Config, DateTime, Machine};
use x68k_frontend::capture::{Pipe, PipeEnd, Sound};
use x68k_frontend::scene::{self, SceneSender};
use x68k_frontend::floppies;
use x68k_frontend::scale::View;
use x68k_frontend::steady::Steady;
use x68k_frontend::terminal::{self, Command, Terminal};

esp_bootloader_esp_idf::esp_app_desc!();

/// SPI clock of the display (40 MHz = 80 MHz / 2, ~30.7 ms full frame).
const LCD_MHZ: u32 = 40;
/// Without joystick packets for this long, all buttons are released. The
/// page repeats its state about every 100 ms.
const JOY_TIMEOUT_MS: u64 = 500;
/// The moving picture for the computer stops when it has not asked for so
/// long; the page repeats its wish every second.
const VIDEO_TIMEOUT_MS: u64 = 3000;
/// BOOT held for this long while the X68000 runs: USB drive mode.
const BOOT_HOLD_MS: u64 = 1000;
/// Target period between screen update starts (25 ms = 40 fps ceiling).
const DRAW_INTERVAL_MS: u64 = 25;
/// On-chip audio synthesis sample rate (matches UAC 1.0 descriptor).
const AUDIO_HZ: u32 = usb_composite::SAMPLE_RATE;

/// N16R8 modules have octal PSRAM. 40 MHz needs no timing tuning (esp-hal
/// 1.2 does not do the tuning that 80 MHz octal PSRAM needs).
const PSRAM_MODE: PsramMode = PsramMode::OctalSpi;
const PSRAM_FREQ: SpiRamFreq = SpiRamFreq::Freq40m;

const RED: u16 = 0xF800;
const BLUE: u16 = 0x001F;
const GREEN: u16 = 0x07E0;

/// Start-up steps, one square each on the panel (left to right).
#[derive(Clone, Copy, Debug)]
enum Step {
    Psram = 0,
    Usb,
    Partition,
    FileSystem,
    IplRom,
    Machine,
    Floppy,
}

/// Note down a step of the start-up, see `trace`.
fn reached(lcd: &mut Lcd<'_>, n: u32) {
    trace::step(n);
    trace::show(lcd, 16 + 3 * 44, 176, n, 0xFFE0, BLUE);
}

fn mark(lcd: &mut Lcd<'_>, step: Step, colour: u16) {
    lcd.rect(8 + step as usize * 32, 8, 24, 24, colour);
}

// ---------------------------------------------------------------------------
// Logging: to esp-println (USB or UART) and into a RAM buffer that keeps the
// start of the log, so it can be shown when the terminal is opened later.

const BOOT_LOG_CAP: usize = 8192;

struct BootLog {
    buf: [u8; BOOT_LOG_CAP],
    len: usize,
}

static BOOT_LOG: Mutex<RefCell<BootLog>> = Mutex::new(RefCell::new(BootLog { buf: [0; BOOT_LOG_CAP], len: 0 }));

const LINE_CAP: usize = 320;

/// A line being formatted, without allocating (the logger runs before the
/// heap exists). Long lines are cut.
struct Line {
    buf: [u8; LINE_CAP],
    len: usize,
}

impl core::fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let n = s.len().min(self.buf.len() - self.len);
        self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}

struct Logger;

fn console_write(bytes: &[u8]) {
    if usb_composite::USB_CDC_ACTIVE.load(Ordering::Acquire) {
        usb_composite::cdc_write(bytes);
    } else {
        Printer::write_bytes(bytes);
    }
}

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let mut line = Line { buf: [0; LINE_CAP], len: 0 };
        let ms = Instant::now().duration_since_epoch().as_millis();
        let _ = write!(line, "[{:6}ms {}] {}", ms, record.level(), record.args());
        // Room for the line end even if the text was cut.
        line.len = line.len.min(line.buf.len() - 2);
        line.buf[line.len] = b'\r';
        line.buf[line.len + 1] = b'\n';
        line.len += 2;
        console_write(&line.buf[..line.len]);
        critical_section::with(|cs| {
            if let Ok(mut l) = BOOT_LOG.borrow(cs).try_borrow_mut() {
                let n = line.len.min(BOOT_LOG_CAP - l.len);
                let at = l.len;
                l.buf[at..at + n].copy_from_slice(&line.buf[..n]);
                l.len += n;
            }
        });
    }

    fn flush(&self) {}
}

static LOGGER: Logger = Logger;

fn dump_boot_log() {
    console_write(b"\r\n--- start-up log ---\r\n");
    critical_section::with(|cs| {
        if let Ok(l) = BOOT_LOG.borrow(cs).try_borrow() {
            console_write(&l.buf[..l.len]);
        }
    });
    console_write(b"--- end of start-up log ---\r\n");
}

fn say(s: &str) {
    console_write(s.as_bytes());
}

/// Keep repeating the panic: the terminal may be opened after it happened.
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    let delay = Delay::new();
    let mut line = Line { buf: [0; LINE_CAP], len: 0 };
    let _ = write!(line, "\r\n*** PANIC: {}\r\n", info);
    trace::panicked(esp_hal::system::Cpu::current() as u32, info.location().map_or(0, |l| l.line()));
    loop {
        console_write(&line.buf[..line.len]);
        dump_boot_log();
        delay.delay_millis(5000);
    }
}

/// Stop with a coloured square for the failed step, repeating the error.
fn fail(lcd: &mut Lcd<'_>, step: Step, colour: u16, msg: &str) -> ! {
    error!("step {:?} failed: {}", step, msg);
    mark(lcd, step, colour);
    let delay = Delay::new();
    let mut line = Line { buf: [0; LINE_CAP], len: 0 };
    let _ = write!(line, "\r\nERROR at step {:?}: {}\r\n", step, msg);
    loop {
        delay.delay_millis(5000);
        dump_boot_log();
        console_write(&line.buf[..line.len]);
    }
}

/// Write and read back the whole PSRAM. Returns the number of bad words.
/// `tick` is called every few milliseconds.
fn test_psram(start: *mut u8, size: usize, mut tick: impl FnMut()) -> usize {
    let words = size / 4;
    let p = start as *mut u32;
    let pattern = |i: usize| (i as u32).wrapping_mul(0x9E37_79B9) ^ 0xA5A5_5A5A;
    for i in 0..words {
        if i % 0x4000 == 0 {
            tick();
        }
        unsafe { p.add(i).write_volatile(pattern(i)) };
    }
    let mut bad = 0;
    for i in 0..words {
        if i % 0x4000 == 0 {
            tick();
        }
        if unsafe { p.add(i).read_volatile() } != pattern(i) {
            bad += 1;
        }
    }
    bad
}

/// ESP32-S3 EXTMEM cache performance counter helpers (read-only).
mod extmem {
    const BASE: usize = 0x600C_4000;
    const DCACHE_CTRL: usize = BASE + 0x00;
    const ICACHE_CTRL: usize = BASE + 0x60;
    const IBUS_ACS_MISS_CNT: usize = BASE + 0xC8;
    const IBUS_ACS_CNT: usize = BASE + 0xCC;
    const DBUS_ACS_FLASH_MISS_CNT: usize = BASE + 0xD0;
    const DBUS_ACS_SPIRAM_MISS_CNT: usize = BASE + 0xD4;
    const DBUS_ACS_CNT: usize = BASE + 0xD8;
    const CACHE_CONF_MISC: usize = BASE + 0x14C;

    #[inline(always)]
    fn read_reg(addr: usize) -> u32 {
        unsafe { (addr as *const u32).read_volatile() }
    }

    pub fn ctrl_regs() -> (u32, u32, u32) {
        (read_reg(ICACHE_CTRL), read_reg(DCACHE_CTRL), read_reg(CACHE_CONF_MISC))
    }

    #[derive(Clone, Copy, Default)]
    pub struct CacheSnap {
        pub ibus_miss: u32,
        pub ibus_cnt: u32,
        pub dbus_flash_miss: u32,
        pub dbus_spiram_miss: u32,
        pub dbus_cnt: u32,
    }

    impl CacheSnap {
        pub fn read() -> Self {
            Self {
                ibus_miss: read_reg(IBUS_ACS_MISS_CNT),
                ibus_cnt: read_reg(IBUS_ACS_CNT),
                dbus_flash_miss: read_reg(DBUS_ACS_FLASH_MISS_CNT),
                dbus_spiram_miss: read_reg(DBUS_ACS_SPIRAM_MISS_CNT),
                dbus_cnt: read_reg(DBUS_ACS_CNT),
            }
        }
    }

    #[derive(Clone, Copy, Default)]
    pub struct CacheAcc {
        pub ibus_miss: u64,
        pub ibus_cnt: u64,
        pub dbus_flash_miss: u64,
        pub dbus_spiram_miss: u64,
        pub dbus_cnt: u64,
    }

    impl CacheAcc {
        pub fn add_delta(&mut self, prev: CacheSnap, cur: CacheSnap) {
            self.ibus_miss += cur.ibus_miss.wrapping_sub(prev.ibus_miss) as u64;
            self.ibus_cnt += cur.ibus_cnt.wrapping_sub(prev.ibus_cnt) as u64;
            self.dbus_flash_miss += cur.dbus_flash_miss.wrapping_sub(prev.dbus_flash_miss) as u64;
            self.dbus_spiram_miss += cur.dbus_spiram_miss.wrapping_sub(prev.dbus_spiram_miss) as u64;
            self.dbus_cnt += cur.dbus_cnt.wrapping_sub(prev.dbus_cnt) as u64;
        }
    }
}

/// Format ratio `num / den` as basis points (`X.XX%`).
fn pct_x100(num: u64, den: u64) -> (u64, u64) {
    if den == 0 {
        return (0, 0);
    }
    let bp = num.saturating_mul(10_000) / den;
    (bp / 100, bp % 100)
}

#[derive(Clone, Copy)]
struct ProfState {
    start: Instant,
    start_cycles: u64,
    start_wakeups: u64,
    /// Emulated cycles skipped in idle loops before the window.
    start_idle: u64,
    /// Times the emulation fell more than 30 ms behind and gave up that time.
    late: u32,
    start_c1_draws: u32,
    start_c1_draw_ms: u32,
    start_opm_keyons: u64,
    start_adpcm_bytes: u64,
    start_audio_samples: u32,
    start_iso_packets: u32,
    run_us: u64,
    audio_us: u64,
    draw_us: u64,
    wait_us: u64,
    draw_count: u32,
    last_cache: extmem::CacheSnap,
    cache: extmem::CacheAcc,
}

/// Short IRAM spin loop (~60 us at 240 MHz) so Core 1 polls USB responsively
/// without thrashing the shared Flash I-Cache.
#[esp_hal::ram]
fn core1_short_spin() {
    let mut n = 4_000u32;
    while n != 0 {
        core::hint::black_box(n);
        n -= 1;
    }
}

/// Core 1 stack for LCD rendering, audio synthesis, and USB composite polling.
static mut APP_CORE_STACK: Stack<16384> = Stack::new();
/// Hot Core 1 workspaces placed in internal SRAM to avoid PSRAM cache contention.
static mut CORE1_SCRATCH: [u16; 1024] = [0; 1024];
static mut CORE1_MIXER: Option<AudioMixer> = None;
static mut CORE1_PKT: Option<DisplayPacket> = None;
static mut MACHINE: Option<Machine> = None;

struct AudioHandoff {
    target_cycle: u64,
    reset_gen: u32,
    opm_events: Vec<(u64, u8, u8)>,
    adpcm_events: Vec<(u64, i16, i16)>,
}

static AUDIO_HANDOFF: Mutex<RefCell<Option<AudioHandoff>>> = Mutex::new(RefCell::new(None));
static AUDIO_HANDOFF_READY: AtomicBool = AtomicBool::new(false);
static CORE1_AUDIO_SAMPLES: AtomicU32 = AtomicU32::new(0);
static CORE1_AUDIO_PEAK: AtomicI32 = AtomicI32::new(0);
static CORE1_AUDIO_SKIPS: AtomicU32 = AtomicU32::new(0);
/// Samples that only hold the last notes, because the X68000 was too slow.
static CORE1_AUDIO_HELD: AtomicU32 = AtomicU32::new(0);

#[derive(Clone)]
struct DisplayPacket {
    video: VideoState,
    view: View,
    rotate180: bool,
    tone: u8,
}

impl DisplayPacket {
    fn copy_from(&mut self, other: &DisplayPacket) {
        self.video.copy_from(&other.video);
        self.view = other.view;
        self.rotate180 = other.rotate180;
        self.tone = other.tone;
    }
}

static DISPLAY_PKT: Mutex<RefCell<Option<DisplayPacket>>> = Mutex::new(RefCell::new(None));
/// The moving picture for the computer (see `x68k_frontend::scene`): core 0
/// packs what has changed, core 1 sends it.
static VIDEO_BYTES: AtomicU32 = AtomicU32::new(0);
static VIDEO_STUCK: AtomicU32 = AtomicU32::new(0);
/// Something on its way was thrown away.
static VIDEO_LOST: AtomicBool = AtomicBool::new(false);
static NEW_VIDEO: Mutex<RefCell<Option<(PipeEnd<&'static Pipe>, Sound)>>> = Mutex::new(RefCell::new(None));
static NEW_VIDEO_READY: AtomicBool = AtomicBool::new(false);
/// Counts while the second core is alive.
static CORE1_TICKS: AtomicU32 = AtomicU32::new(0);
/// The sound goes with the pictures.
static SOUND_ON: AtomicBool = AtomicBool::new(false);

static NEED_SNAPSHOT: AtomicBool = AtomicBool::new(false);
static FORCE_DRAW: AtomicBool = AtomicBool::new(false);
/// The program swaps pages: the second core copies the screen before it draws
/// it (see `x68k_frontend::steady`).
static STEADY: AtomicBool = AtomicBool::new(false);
static CORE1_DRAWS: AtomicU32 = AtomicU32::new(0);
static CORE1_DRAW_MS_TOTAL: AtomicU32 = AtomicU32::new(0);
/// What core 1 spends its time on, in 256 cycles: making the sound, talking
/// to the USB, waiting for the registers of the next picture, copying the
/// screen. The rest is the drawing itself.
static CORE1_SPENT: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
const SPENT_SOUND: usize = 0;
const SPENT_USB: usize = 1;
const SPENT_WAIT: usize = 2;
const SPENT_COPY: usize = 3;

/// Add the time since `start` to one of `CORE1_SPENT`; returns the time now.
#[inline(always)]
fn spent(what: usize, start: u32) -> u32 {
    let now = esp_hal::xtensa_lx::timer::get_cycle_count();
    CORE1_SPENT[what].fetch_add(now.wrapping_sub(start) >> 8, Ordering::Relaxed);
    now
}

#[derive(Clone, Copy)]
struct VramPtrs {
    tvram: *const u8,
    gvram: *const u8,
    pcg: *const u8,
    written: *const u8,
}

unsafe impl Send for VramPtrs {}

struct Core1Audio {
    usb: usb_composite::UsbComposite,
    mixer: &'static mut AudioMixer,
    opm_q: VecDeque<(u64, u8, u8)>,
    adpcm_q: VecDeque<(u64, i16, i16)>,
    chunk_buf: [i16; 64],
    local_target: u64,
    local_reset_gen: u32,
    /// What the computer gets: the picture, its sound.
    video: Option<(PipeEnd<&'static Pipe>, Sound)>,
    /// When the sound for the pictures was last taken from `usb`'s buffer.
    sound_time: Instant,
    /// The chunk being sent is one of the sound's.
    sending_sound: bool,
}

impl Core1Audio {
    /// Send what there is of the picture and the sound, without waiting.
    fn send_video(&mut self) {
        if NEW_VIDEO_READY.load(Ordering::Acquire) {
            NEW_VIDEO_READY.store(false, Ordering::Release);
            critical_section::with(|cs| self.video = NEW_VIDEO.borrow(cs).borrow_mut().take());
        }
        let Some((scene, sound)) = self.video.as_mut() else { return };
        if self.usb.take_cut_off() {
            scene.clear();
            sound.clear();
            VIDEO_STUCK.store(self.usb.stuck as u32, Ordering::Relaxed);
            VIDEO_LOST.store(true, Ordering::Release);
        }
        // A chunk that was begun has to be finished first.
        if !self.usb.in_chunk() {
            self.sending_sound = sound.waiting() > 0;
            if !self.sending_sound && scene.waiting() == 0 {
                return;
            }
        }
        let n = if self.sending_sound { self.usb.send_chunks(sound) } else { self.usb.send_chunks(scene) };
        VIDEO_BYTES.fetch_add(n as u32, Ordering::Relaxed);
    }

    /// Is the sound for the pictures wanted? Then nobody may be there to take
    /// it from the buffer at its pace: do that here.
    fn sound_for_pictures(&mut self, streaming: bool) -> bool {
        let on = SOUND_ON.load(Ordering::Acquire) && self.video.is_some();
        let ms = self.sound_time.elapsed().as_millis();
        if !on || ms > 100 {
            self.sound_time = Instant::now();
        } else if ms > 0 {
            self.sound_time += Duration::from_millis(ms);
            if !streaming {
                self.usb.skip_pcm(ms as usize * AUDIO_HZ as usize / 1000);
            }
        }
        on
    }

    /// `n` samples of `chunk_buf` are ready.
    fn push_sound(&mut self, n: usize, for_pictures: bool) {
        self.usb.push_pcm(&self.chunk_buf[..n * 2]);
        if let (true, Some((_, s))) = (for_pictures, self.video.as_mut()) {
            s.push(&self.chunk_buf[..n * 2], picture_time());
        }
        CORE1_AUDIO_SAMPLES.fetch_add(n as u32, Ordering::Relaxed);
    }
}

/// The state of the serial port's hardware, to find out why it stops.
fn log_port(when: &str) {
    let [depth, info, tx, ictl, isiz, octl, osiz, ints] = usb_composite::port_state();
    info!(
        "usb: {}: fifo {} info {} tx {}+{}, in ctl {:08X} siz {:08X}, out ctl {:08X} siz {:08X}, ints {:08X}, {} packets in, {} repairs",
        when,
        depth,
        info,
        tx & 0xFFFF,
        tx >> 16,
        ictl,
        isiz,
        octl,
        osiz,
        ints,
        usb_composite::USB_OUT_PACKETS.load(Ordering::Relaxed),
        usb_composite::USB_OUT_REPAIRS.load(Ordering::Relaxed)
    );
}

/// The clock of the pictures and their sound, in milliseconds.
fn picture_time() -> u32 {
    Instant::now().duration_since_epoch().as_millis() as u32
}

impl display::TickHook for Core1Audio {
    fn on_tick(&mut self) {
        CORE1_TICKS.fetch_add(1, Ordering::Relaxed);
        storage::wait_if_asked();
        let start = esp_hal::xtensa_lx::timer::get_cycle_count();
        self.usb.poll();
        self.send_video();
        let start = spent(SPENT_USB, start);
        let mut do_reset = false;
        if AUDIO_HANDOFF_READY.swap(false, Ordering::AcqRel) {
            critical_section::with(|cs| {
                if let Some(h) = AUDIO_HANDOFF.borrow(cs).borrow_mut().as_mut() {
                    self.local_target = h.target_cycle;
                    if h.reset_gen != self.local_reset_gen {
                        self.local_reset_gen = h.reset_gen;
                        do_reset = true;
                        h.opm_events.clear();
                        h.adpcm_events.clear();
                    } else {
                        for ev in h.opm_events.drain(..) {
                            if self.opm_q.len() < 4096 {
                                self.opm_q.push_back(ev);
                            }
                        }
                        for ev in h.adpcm_events.drain(..) {
                            if self.adpcm_q.len() < 8192 {
                                self.adpcm_q.push_back(ev);
                            }
                        }
                    }
                }
            });
        }
        if do_reset {
            *self.mixer = AudioMixer::new(AUDIO_HZ, self.local_target);
            self.opm_q.clear();
            self.adpcm_q.clear();
            self.usb.clear_pcm();
            return;
        }
        let streaming = usb_composite::USB_AUDIO_STREAMING.load(Ordering::Acquire);
        let for_pictures = self.sound_for_pictures(streaming);
        let mut did_synth = false;
        if usb_composite::USB_TEST_TONE.load(Ordering::Relaxed) {
            self.mixer.skip_until(self.local_target, &mut self.opm_q, &mut self.adpcm_q);
            self.usb.clear_pcm();
        } else if streaming || for_pictures {
            if self.local_target > self.mixer.last_cycle().saturating_add(2_500_000) {
                self.mixer.skip_until(self.local_target - 500_000, &mut self.opm_q, &mut self.adpcm_q);
                CORE1_AUDIO_SKIPS.fetch_add(1, Ordering::Relaxed);
            }
            if self.usb.pcm_len_frames() < 768 && self.usb.pcm_free_frames() >= 32 {
                let n = self.mixer.render_chunk(
                    self.local_target,
                    32,
                    &mut self.opm_q,
                    &mut self.adpcm_q,
                    &mut self.chunk_buf,
                );
                if n > 0 {
                    self.push_sound(n, for_pictures);
                    let mut peak = CORE1_AUDIO_PEAK.load(Ordering::Relaxed);
                    let mut changed = false;
                    for &s in &self.chunk_buf[..n * 2] {
                        let a = (s as i32).abs();
                        if a > peak {
                            peak = a;
                            changed = true;
                        }
                    }
                    if changed {
                        CORE1_AUDIO_PEAK.store(peak, Ordering::Relaxed);
                    }
                    did_synth = true;
                } else if self.usb.pcm_len_frames() < 384 {
                    // Keep USB audio continuous with gentle >>7 ADPCM decay when emulation runs below 10 MHz.
                    let n = self.mixer.render_free_run(32, &mut self.chunk_buf);
                    self.push_sound(n, for_pictures);
                    CORE1_AUDIO_HELD.fetch_add(n as u32, Ordering::Relaxed);
                    did_synth = true;
                }
            }
        } else {
            self.mixer.skip_until(self.local_target, &mut self.opm_q, &mut self.adpcm_q);
            self.usb.clear_pcm();
        }
        if did_synth {
            spent(SPENT_SOUND, start);
            self.usb.poll();
        }
    }
}

fn core1_main(
    mut lcd: Box<Lcd<'static>>,
    vram: VramPtrs,
    core1_pkt: &'static mut DisplayPacket,
    core1_scratch: &'static mut [u16],
    mut audio: Core1Audio,
    mut steady: Steady,
) -> ! {
    use display::TickHook as _;
    storage::core1_started();
    let mut last_draw = Instant::now() - Duration::from_millis(DRAW_INTERVAL_MS);
    loop {
        audio.on_tick();
        let forced = FORCE_DRAW.load(Ordering::Acquire) && FORCE_DRAW.swap(false, Ordering::AcqRel);
        if !forced && last_draw.elapsed() < Duration::from_millis(DRAW_INTERVAL_MS) {
            core1_short_spin();
            continue;
        }
        let frame_start = Instant::now();
        if !NEED_SNAPSHOT.load(Ordering::Acquire) {
            critical_section::with(|cs| {
                if let Some(src) = DISPLAY_PKT.borrow(cs).borrow().as_ref() {
                    core1_pkt.copy_from(src);
                }
            });
            NEED_SNAPSHOT.store(true, Ordering::Release);
        }
        let copied = steady.look(&core1_pkt.video, frame_start.duration_since_epoch().as_millis() as u32);
        STEADY.store(copied, Ordering::Release);
        let (mut tvram, mut gvram) = (vram.tvram, vram.gvram);
        if copied {
            // The registers as they are now, not as they were when the last
            // picture was begun; then the memories, before the next swap.
            let start = esp_hal::xtensa_lx::timer::get_cycle_count();
            NEED_SNAPSHOT.store(true, Ordering::Release);
            while NEED_SNAPSHOT.load(Ordering::Acquire) && frame_start.elapsed() < Duration::from_millis(60) {
                audio.on_tick();
            }
            critical_section::with(|cs| {
                if let Some(src) = DISPLAY_PKT.borrow(cs).borrow().as_ref() {
                    core1_pkt.copy_from(src);
                }
            });
            let start = spent(SPENT_WAIT, start);
            // SAFETY: the memories are as large as they have to be.
            unsafe { steady.copy(&core1_pkt.video, vram.gvram, vram.tvram, vram.written, || audio.on_tick()) };
            spent(SPENT_COPY, start);
            (tvram, gvram) = (steady.tvram(), steady.gvram());
        }
        if core1_pkt.tone != lcd.tone {
            lcd.set_tone(core1_pkt.tone, &mut audio);
        }
        if core1_pkt.rotate180 != lcd.rotate180 {
            lcd.set_rotation(core1_pkt.rotate180);
        }
        unsafe {
            lcd.draw_snapshot(
                &core1_pkt.video,
                tvram,
                gvram,
                vram.pcg,
                core1_pkt.view,
                core1_scratch,
                &mut audio,
            );
        }
        let draw_ms = frame_start.elapsed().as_millis() as u32;
        last_draw = frame_start;
        trace::step(0x20);
        CORE1_DRAWS.fetch_add(1, Ordering::Relaxed);
        CORE1_DRAW_MS_TOTAL.fetch_add(draw_ms, Ordering::Relaxed);
    }
}

#[allow(clippy::too_many_arguments)]
fn log_bench_window(label: &str, prof_label: &str, range: &str, m: &Machine, p: ProfState, pace_10mhz: bool) {
    let total_us = p.start.elapsed().as_micros();
    let ms = (total_us / 1000).max(1);
    let cyc = (m.cycles() - p.start_cycles).max(1);
    let khz = cyc * 1000 / ms / 1000;
    let other_us = total_us.saturating_sub(p.run_us + p.audio_us + p.draw_us + p.wait_us);
    let total_ns_x10 = total_us.saturating_mul(10_000) / cyc;
    let run_ns_x10 = p.run_us.saturating_mul(10_000) / cyc;
    let aud_ns_x10 = p.audio_us.saturating_mul(10_000) / cyc;
    let draw_ns_x10 = p.draw_us.saturating_mul(10_000) / cyc;
    let wait_ns_x10 = p.wait_us.saturating_mul(10_000) / cyc;
    let other_ns_x10 = other_us.saturating_mul(10_000) / cyc;
    let c1_draws = CORE1_DRAWS.load(Ordering::Relaxed).wrapping_sub(p.start_c1_draws);
    let c1_ms = CORE1_DRAW_MS_TOTAL.load(Ordering::Relaxed).wrapping_sub(p.start_c1_draw_ms);
    let c1_avg_ms = if c1_draws > 0 { c1_ms / c1_draws } else { 0 };
    let (run_p, run_f) = pct_x100(p.run_us, total_us);
    let (aud_p, aud_f) = pct_x100(p.audio_us, total_us);
    let (draw_p, draw_f) = pct_x100(p.draw_us, total_us);
    let (wait_p, wait_f) = pct_x100(p.wait_us, total_us);
    let (oth_p, oth_f) = pct_x100(other_us, total_us);
    let keyons = m.bus.opm.keyon_count - p.start_opm_keyons;
    let adpcm_bytes = m.bus.adpcm.bytes_played - p.start_adpcm_bytes;
    let wakeups = m.bus.stats.event_wakeups - p.start_wakeups;
    let cyc_per_w = cyc / wakeups.max(1);
    let (idle_p, idle_f) = pct_x100(m.cpu.idle_cycles() - p.start_idle, cyc);
    let (im_p, im_f) = pct_x100(p.cache.ibus_miss, p.cache.ibus_cnt);
    let (dm_p, dm_f) = pct_x100(p.cache.dbus_spiram_miss, p.cache.dbus_cnt);
    let (sw, sh) = render::screen_size(&m.bus);
    let audio_samples = CORE1_AUDIO_SAMPLES.load(Ordering::Relaxed).wrapping_sub(p.start_audio_samples);
    let audio_peak = CORE1_AUDIO_PEAK.load(Ordering::Relaxed);
    info!(
        "{}: frames {}, {} cycles in {} ms => {} kHz ({}% of 10 MHz), {}x{}, pace={}, audio {} Hz, peak={}, keyons={}, adpcm={} B, samples={}, iso_pkts={}, underruns={}, iso_resets={}, skips={}",
        label,
        range,
        cyc,
        ms,
        khz,
        khz / 100,
        sw,
        sh,
        if pace_10mhz { "10MHz" } else { "MAX" },
        AUDIO_HZ,
        audio_peak,
        keyons,
        adpcm_bytes,
        audio_samples,
        usb_composite::USB_ISO_PACKETS.load(Ordering::Relaxed),
        usb_composite::USB_ISO_UNDERRUNS.load(Ordering::Relaxed),
        usb_composite::USB_ISO_RESETS.load(Ordering::Relaxed),
        CORE1_AUDIO_SKIPS.load(Ordering::Relaxed)
    );
    info!(
        "{}: total={}.{} ns/c ({} kHz) | run={}.{} ns/c ({}.{:02}%) | audio={}.{} ns/c ({}.{:02}%) | handoff={}.{} ns/c ({}.{:02}%, {}x) | c1={}x/{}ms | wait={}.{} ns/c ({}.{:02}%) | other={}.{} ns/c ({}.{:02}%) | w={} ({} c/w) | idle={}.{:02}% | late={}x",
        prof_label,
        total_ns_x10 / 10, total_ns_x10 % 10, khz,
        run_ns_x10 / 10, run_ns_x10 % 10, run_p, run_f,
        aud_ns_x10 / 10, aud_ns_x10 % 10, aud_p, aud_f,
        draw_ns_x10 / 10, draw_ns_x10 % 10, draw_p, draw_f, p.draw_count,
        c1_draws, c1_avg_ms,
        wait_ns_x10 / 10, wait_ns_x10 % 10, wait_p, wait_f,
        other_ns_x10 / 10, other_ns_x10 % 10, oth_p, oth_f,
        wakeups, cyc_per_w, idle_p, idle_f, p.late
    );
    let spent = |k: usize| CORE1_SPENT[k].swap(0, Ordering::Relaxed) as u64 * 256 / 240_000 * 1000 / ms;
    info!(
        "{}: core 1, of 1000 ms: sound {}, usb {}, wait {}, copy {} (both with the sound and usb meanwhile), {} pictures",
        prof_label,
        spent(SPENT_SOUND),
        spent(SPENT_USB),
        spent(SPENT_WAIT),
        spent(SPENT_COPY),
        c1_draws as u64 * 1000 / ms
    );
    info!(
        "{}: sound for the USB: {} packets in {} ms, longest pause {} us, {} pauses over 0.9 ms; {} of {} samples only held the last notes",
        prof_label,
        usb_composite::USB_ISO_PACKETS.load(Ordering::Relaxed).wrapping_sub(p.start_iso_packets),
        ms,
        usb_composite::USB_LONGEST_GAP.load(Ordering::Relaxed) / 240,
        usb_composite::USB_LONG_GAPS.load(Ordering::Relaxed),
        CORE1_AUDIO_HELD.load(Ordering::Relaxed),
        audio_samples
    );
    info!(
        "{}: ibus miss={}/{} ({}.{:02}%) | dbus spiram miss={}/{} ({}.{:02}%) | dbus flash miss={}",
        prof_label,
        p.cache.ibus_miss, p.cache.ibus_cnt, im_p, im_f,
        p.cache.dbus_spiram_miss, p.cache.dbus_cnt, dm_p, dm_f,
        p.cache.dbus_flash_miss
    );
}

/// Return `"SRAM"` for internal ESP32-S3 RAM (`0x3FC0_0000+`) or `"PSRAM"`.
fn ptr_region(p: *const u8) -> &'static str {
    if (p as usize) >= 0x3FC0_0000 { "SRAM" } else { "PSRAM" }
}

fn log_ptrs(m: &Machine) {
    let mp = m as *const Machine as *const u8;
    let pcg = m.bus.sprite.pcg.as_ptr();
    let regs = m.bus.sprite.regs.as_ptr() as *const u8;
    let pal = m.bus.vc.palette.as_ptr() as *const u8;
    let nz = m.bus.mem.tvram_row_nz.as_ptr() as *const u8;
    let sram = m.bus.mem.sram.as_ptr();
    let ram = m.bus.mem.ram.as_ptr();
    info!(
        "ptrs: machine={:p}({}) pcg={:p}({}) regs={:p}({}) pal={:p}({}) nz={:p}({}) sram={:p}({}) ram={:p}({})",
        mp, ptr_region(mp),
        pcg, ptr_region(pcg),
        regs, ptr_region(regs),
        pal, ptr_region(pal),
        nz, ptr_region(nz),
        sram, ptr_region(sram),
        ram, ptr_region(ram)
    );
}

/// Put image `first` into drive 0 and the one after it into drive 1.
fn insert_floppies(m: &mut Machine, fs: &storage::Fs, disks: &[String], first: usize) {
    for drive in 0..2 {
        m.eject_floppy(drive);
        if let Some(name) = disks.get(first + drive) {
            if fs.disk(name).is_some_and(|d| m.insert_floppy(drive, Box::new(d), false)) {
                info!("FD{}: {}", drive, name);
            }
        }
    }
}

/// Bytes written to the floppies that are only in RAM.
fn unsaved(m: &mut Machine) -> usize {
    (0..2).map(|drive| m.floppy(drive).map_or(0, |f| f.unsaved())).sum()
}

#[allow(clippy::large_stack_frames)]
#[main]
fn main() -> ! {
    unsafe {
        let _ = log::set_logger_racy(&LOGGER);
        log::set_max_level_racy(log::LevelFilter::Info);
    }
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let reason = reset_reason();
    let mut want_drive = drive::take_request();
    let (starts, ended_at, panic_line) = trace::begin();
    info!("x68k-esp32s3 {} start (reset_reason={:?})", env!("CARGO_PKG_VERSION"), reason);

    // Use the 64 KB reclaimed bootloader RAM region as internal SRAM heap,
    // leaving maximum space for .stack and avoiding extra .bss heap pressure.
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 65536);

    // The panel first, so that it shows how far the start-up got.
    let dc = Output::new(peripherals.GPIO2, Level::High, OutputConfig::default());
    let rst = Output::new(peripherals.GPIO1, Level::High, OutputConfig::default());
    let spi =
        Spi::new(peripherals.SPI2, SpiConfig::default().with_frequency(Rate::from_mhz(LCD_MHZ)).with_mode(Mode::_0))
            .unwrap()
            .with_sck(peripherals.GPIO41)
            .with_mosi(peripherals.GPIO42)
            .with_cs(peripherals.GPIO3)
            .with_dma(peripherals.DMA_CH0)
            .with_buffers(dma_rx_buffer!(64).unwrap(), dma_tx_buffer!(64).unwrap());
    let tx_a = dma_tx_buffer!(display::BAND_BYTES).unwrap();
    let tx_b = dma_tx_buffer!(display::BAND_BYTES).unwrap();
    let mut lcd = Box::new(Lcd::new(spi, dc, rst, tx_a, tx_b));
    lcd.init();
    lcd.fill(BLUE);
    info!("panel: initialised, SPI {} MHz, filled blue (reset_reason={:?})", LCD_MHZ, reason);
    info!("start {} since power on, the one before ended at step {:02X} (panic: line {})", starts, ended_at, panic_line);
    for (i, n) in [starts, reason.map_or(0, |r| r as u32), ended_at].into_iter().enumerate() {
        trace::show(&mut lcd, 16 + i * 44, 176, n, 0xFFFF, BLUE);
    }
    reached(&mut lcd, 1);
    // Pause briefly with the blue screen visible before touching PSRAM so
    // logs remain easy to read if anything fails later. BOOT pressed from now
    // on (not during the reset, which would start the ROM's download mode)
    // selects USB drive mode.
    let boot_button = Input::new(peripherals.GPIO0, InputConfig::default().with_pull(Pull::Up));
    info!("BOOT button: {}", if boot_button.is_low() { "pressed" } else { "not pressed" });
    if !want_drive {
        lcd.text(16, 208, &messages::HINT, 1, 0xFFFF, BLUE);
        for _ in 0..200 {
            Delay::new().delay_millis(10);
            if boot_button.is_low() {
                want_drive = true;
                break;
            }
        }
    }

    reached(&mut lcd, 2);
    // 8 MB octal PSRAM for the X68000's memories, tested before use.
    // Match flash_frequency to the 40 MHz DIO flash header so octal_spi_impl
    // does not overclock SPI0 XIP flash to 80 MHz without timing tuning.
    let psram = Psram::new(
        peripherals.PSRAM,
        PsramConfig {
            mode: PSRAM_MODE,
            flash_frequency: FlashFreq::FlashFreq40m,
            ram_frequency: PSRAM_FREQ,
            ..Default::default()
        },
    );
    reached(&mut lcd, 3);
    let (start, size) = psram.raw_parts();
    if size == 0 {
        fail(&mut lcd, Step::Psram, RED, "PSRAM not found");
    }
    let t = Instant::now();
    info!("PSRAM: test {} bytes at {:p}", size, start);
    reached(&mut lcd, 4);
    let bad = test_psram(start, size, || want_drive |= boot_button.is_low());
    info!("PSRAM: {} bytes at {:p}, test {} bad words in {} ms", size, start, bad, t.elapsed().as_millis());
    reached(&mut lcd, 5);
    if bad != 0 {
        fail(&mut lcd, Step::Psram, RED, &format!("PSRAM test: {} bad words", bad));
    }
    esp_alloc::psram_allocator!(&psram);
    info!("heap: {} bytes free", esp_alloc::HEAP.free());
    reached(&mut lcd, 6);
    mark(&mut lcd, Step::Psram, GREEN);

    // USB-OTG will be initialized on Core 1 after all boot checks finish so
    // USB-Serial-JTAG remains available if any early step fails.
    mark(&mut lcd, Step::Usb, GREEN);

    // ROMs and disks from flash.
    let flash = FlashStorage::new(peripherals.FLASH);
    let part = match storage::open_partition(flash) {
        Ok(p) => p,
        Err(e) => fail(&mut lcd, Step::Partition, RED, &e),
    };
    mark(&mut lcd, Step::Partition, GREEN);
    let usb_fs = peripherals.USB_FS;
    let usb_dp = peripherals.GPIO20;
    let usb_dm = peripherals.GPIO19;
    if want_drive || boot_button.is_low() {
        drive::run(&mut lcd, part, Usb::new_fs(usb_fs, usb_dp, usb_dm), &boot_button, drive::Reason::Asked);
    }
    reached(&mut lcd, 7);
    let fs = match storage::Fs::mount(part.clone()) {
        Ok(f) => f,
        Err(e) => {
            error!("{}", e);
            drive::run(&mut lcd, part, Usb::new_fs(usb_fs, usb_dp, usb_dm), &boot_button, drive::Reason::NoVolume);
        }
    };
    let files = fs.list();
    for f in &files {
        info!("x68k partition: {} {} bytes", f.name, f.size);
    }
    mark(&mut lcd, Step::FileSystem, GREEN);
    let iplrom = match fs.read_file("IPLROM.DAT") {
        Some(d) => d,
        None => {
            error!("IPLROM.DAT not found in the x68k partition");
            drive::run(&mut lcd, part, Usb::new_fs(usb_fs, usb_dp, usb_dm), &boot_button, drive::Reason::NoRom);
        }
    };
    reached(&mut lcd, 8);
    let cgrom = fs.read_file("CGROM.DAT");
    if cgrom.is_none() {
        info!("CGROM.DAT not found: text will be invisible");
    }
    mark(&mut lcd, Step::IplRom, GREEN);
    // Pre-allocate hot audio event queues in internal SRAM before Machine::new
    // allocates sprite/palette/tvram_row_nz and overflows cold 16 KB SRAM to PSRAM.
    // Right-size to ~16 KB total (VecDeque allocates (n+1).next_power_of_two() slots).
    critical_section::with(|cs| {
        *AUDIO_HANDOFF.borrow(cs).borrow_mut() = Some(AudioHandoff {
            target_cycle: 0,
            reset_gen: 0,
            opm_events: Vec::with_capacity(128),
            adpcm_events: Vec::with_capacity(256),
        });
    });
    let core1_opm_q: VecDeque<(u64, u8, u8)> = VecDeque::with_capacity(127);
    let core1_adpcm_q: VecDeque<(u64, i16, i16)> = VecDeque::with_capacity(511);
    let m: &'static mut Machine = unsafe {
        let slot = &mut *core::ptr::addr_of_mut!(MACHINE);
        *slot = Some(Machine::new(
            Config { ram_size: 2 * 1024 * 1024, date: DateTime::DEFAULT },
            &iplrom,
            cgrom.as_deref(),
        ));
        slot.as_mut().unwrap()
    };
    drop(iplrom);
    drop(cgrom);
    log_ptrs(m);
    {
        let oq = core1_opm_q.as_slices().0.as_ptr() as *const u8;
        let aq = core1_adpcm_q.as_slices().0.as_ptr() as *const u8;
        info!(
            "qptrs: opm_q={:p}({} cap={}) adpcm_q={:p}({} cap={})",
            oq, ptr_region(oq), core1_opm_q.capacity(),
            aq, ptr_region(aq), core1_adpcm_q.capacity()
        );
    }
    mark(&mut lcd, Step::Machine, GREEN);
    reached(&mut lcd, 9);
    let mut disks = floppies::sorted(files.iter().map(|f| f.name.as_str()));
    disks.retain(|name| {
        let ok = fs.disk(name).is_some_and(|d| Floppy::new(Box::new(d), false).is_some());
        if !ok {
            error!("{}: cannot use as a floppy image", name);
        }
        ok
    });
    // The image in drive 0; drive 1 has the one after it.
    let mut first_disk = 0;
    insert_floppies(m, &fs, &disks, first_disk);
    mark(&mut lcd, Step::Floppy, GREEN);
    m.bus.opm.audio_enabled = true;
    m.bus.adpcm.audio_enabled = true;
    let core1_mixer: &'static mut AudioMixer = unsafe {
        let slot = &mut *core::ptr::addr_of_mut!(CORE1_MIXER);
        *slot = Some(AudioMixer::new(AUDIO_HZ, m.cycles()));
        slot.as_mut().unwrap()
    };
    core1_mixer.sync_opm_state(&m.bus.opm.regs);
    critical_section::with(|cs| {
        if let Some(h) = AUDIO_HANDOFF.borrow(cs).borrow_mut().as_mut() {
            h.target_cycle = m.cycles();
        }
    });
    info!("audio: enabled at {} Hz (Core 1 synth + USB UAC1)", AUDIO_HZ);
    info!("heap after setup: {} bytes free; running", esp_alloc::HEAP.free());
    // Let the squares be seen before the X68000 screen replaces them. The
    // hint about BOOT is still on the panel.
    for _ in 0..100 {
        Delay::new().delay_millis(10);
        if boot_button.is_low() {
            info!("BOOT button: USB drive mode");
            drive::request();
        }
    }

    let mut term = Terminal::new();
    // Start with a 1:1 window on the bottom left of the 768x512 screen,
    // where the A> prompt is; Ctrl+] v switches to the whole screen.
    let mut view = View::Crop { x: 0, y: 272 };
    let mut rotate180 = false;
    let mut tone = 0u8;

    // Seed the shared display snapshot and launch LCD + USB + audio on Core 1.
    let init_pkt = DisplayPacket { video: VideoState::from_bus(&m.bus), view, rotate180, tone };
    let core1_pkt: &'static mut DisplayPacket = unsafe {
        let slot = &mut *core::ptr::addr_of_mut!(CORE1_PKT);
        *slot = Some(init_pkt.clone());
        slot.as_mut().unwrap()
    };
    critical_section::with(|cs| {
        *DISPLAY_PKT.borrow(cs).borrow_mut() = Some(init_pkt);
    });
    let vram_ptrs = VramPtrs {
        tvram: m.bus.mem.tvram.as_ptr(),
        gvram: m.bus.mem.gvram.as_ptr(),
        pcg: m.bus.sprite.pcg.as_ptr(),
        written: m.bus.mem.written.as_ptr(),
    };
    let steady = Steady::new();
    let core1_scratch: &'static mut [u16] = unsafe { &mut *core::ptr::addr_of_mut!(CORE1_SCRATCH) };

    reached(&mut lcd, 0x0A);
    let mut cpu_control = CpuControl::new(peripherals.CPU_CTRL);
    let _app_core = cpu_control
        .start_app_core(unsafe { &mut *core::ptr::addr_of_mut!(APP_CORE_STACK) }, move || {
            // Switch console output from USB-Serial-JTAG to USB-OTG CDC ring buffer.
            usb_composite::USB_CDC_ACTIVE.store(true, Ordering::Release);
            trace::step(0x10);
            let usb_otg = Usb::new_fs(usb_fs, usb_dp, usb_dm);
            let mut usb = usb_composite::UsbComposite::new(usb_otg);
            trace::step(0x11);
            usb.poll();
            trace::step(0x12);
            let audio = Core1Audio {
                usb,
                mixer: core1_mixer,
                opm_q: core1_opm_q,
                adpcm_q: core1_adpcm_q,
                chunk_buf: [0i16; 64],
                local_target: 0,
                local_reset_gen: 0,
                video: None,
                sound_time: Instant::now(),
                sending_sound: false,
            };
            core1_main(lcd, vram_ptrs, core1_pkt, core1_scratch, audio, steady);
        })
        .unwrap();
    info!("display+usb+audio: running on Core 1 (SPI {} MHz, interval {} ms, {} Hz)", LCD_MHZ, DRAW_INTERVAL_MS, AUDIO_HZ);

    let mut frames = 0u64;
    let mut quiet_polls = 0u32;
    let mut stat_time = Instant::now();
    let mut stat_cycles = m.cycles();
    let mut prof: Option<ProfState> = None;
    let boot = Instant::now();
    let mut greeted = false;
    // Joystick packets from web/pad.html; released when they stop coming.
    let mut joy_packets = 0u32;
    let mut joy_time = Instant::now();
    let mut joy_active = false;
    let mut pace_10mhz = true;
    let mut pace_origin_time = Instant::now();
    let mut pace_origin_cycles = m.cycles();
    let pace_delay = Delay::new();
    let mut last_screen_size = render::screen_size(&m.bus);
    // Set when a command was held back because it loses unsaved changes.
    let mut warned: Option<Instant> = None;
    // Since when BOOT is held; a second press is needed after it took effect.
    let mut boot_held: Option<Instant> = None;
    let mut boot_used = false;
    // Pictures for the page: when it last asked, and since when they go out.
    let mut video_packets = 0u32;
    let mut video_time = Instant::now();
    let mut video_since: Option<Instant> = None;
    let (mut core1_ticks, mut core1_time, mut watched) = (0u32, Instant::now(), Instant::now());
    let mut scene: Option<SceneSender<&'static Pipe>> = None;
    let (mut sent, mut left_out, mut pack_us, mut pack_max) = (0u32, 0u32, 0u64, 0u64);

    loop {
        // Input from the CDC terminal (or 1200-baud bootloader request).
        if usb_composite::USB_BOOTLOADER_REQ.load(Ordering::Acquire) {
            say("\r\n[boot] Entering ROM download mode (0x303a:0x1001)...\r\n");
            Delay::new().delay_millis(150);
            usb_composite::enter_download_mode();
        }
        let mut buf = [0u8; 64];
        let mut n = 0;
        while n < buf.len() {
            match usb_composite::cdc_read_byte() {
                Some(b) => {
                    buf[n] = b;
                    n += 1;
                }
                None => break,
            }
        }
        for &b in &buf[..n] {
            term.feed(b);
        }
        if term.typed && !greeted {
            // The terminal was probably opened after the start-up.
            greeted = true;
            dump_boot_log();
            say(terminal::HELP);
        }
        if term.joy_packets != joy_packets {
            joy_packets = term.joy_packets;
            joy_time = Instant::now();
            if !joy_active {
                joy_active = true;
                say("\r\n[pad] joystick input on\r\n");
            }
        } else if joy_active && joy_time.elapsed() >= Duration::from_millis(JOY_TIMEOUT_MS) {
            joy_active = false;
            term.release_all();
            say("\r\n[pad] joystick input stopped, buttons released\r\n");
        }
        if term.video_packets != video_packets {
            video_packets = term.video_packets;
            video_time = Instant::now();
            if core::mem::take(&mut term.video_afresh) {
                if let Some(s) = scene.as_mut() {
                    s.renew();
                }
            }
        }
        let video = term.video && video_time.elapsed() < Duration::from_millis(VIDEO_TIMEOUT_MS);
        if video && video_since.is_none() {
            if let Some(s) = scene.as_mut() {
                s.renew();
            } else {
                let pipe: &'static Pipe = Box::leak(Box::new(Pipe::new(scene::PIPE)));
                scene = Some(SceneSender::new(pipe));
                let ends = (PipeEnd(pipe), Sound::new(AUDIO_HZ as u16));
                critical_section::with(|cs| *NEW_VIDEO.borrow(cs).borrow_mut() = Some(ends));
                NEW_VIDEO_READY.store(true, Ordering::Release);
            }
            (sent, left_out, pack_us, pack_max) = (0, 0, 0, 0);
            VIDEO_BYTES.store(0, Ordering::Relaxed);
            video_since = Some(Instant::now());
            log_port("video on");
        } else if let (false, Some(since)) = (video, video_since) {
            video_since = None;
            log_port("video off");
            let ms = since.elapsed().as_millis().max(1);
            let bytes = VIDEO_BYTES.load(Ordering::Relaxed) as u64;
            info!(
                "video: {} pictures in {} ms ({}.{}/s), {} left out, packing {} us on average, {} at most, {} KB ({} KB/s), stuck {}, last request {} ms ago",
                sent,
                ms,
                sent as u64 * 1000 / ms,
                sent as u64 * 10000 / ms % 10,
                left_out,
                pack_us / (sent + left_out).max(1) as u64,
                pack_max,
                bytes / 1024,
                bytes * 1000 / 1024 / ms,
                VIDEO_STUCK.load(Ordering::Relaxed),
                video_time.elapsed().as_millis()
            );
        }
        // The second core has stopped (a panic there cannot be seen: it runs
        // the panel and USB). Start again; the panel then shows how it ended.
        let ticks = CORE1_TICKS.load(Ordering::Relaxed);
        if ticks != core1_ticks || watched.elapsed() > Duration::from_millis(1000) {
            (core1_ticks, core1_time) = (ticks, Instant::now());
        } else if core1_time.elapsed() > Duration::from_millis(5000) {
            usb_composite::leave_bus();
            esp_hal::system::software_reset();
        }
        watched = Instant::now();
        let sound = video && term.video_sound;
        SOUND_ON.store(sound, Ordering::Release);
        let joy = term.take_joy();
        m.set_joy(0, joy[0]);
        m.set_joy(1, joy[1]);
        if n == 0 {
            quiet_polls += 1;
            if quiet_polls == 3 {
                term.flush_escape();
            }
        } else {
            quiet_polls = 0;
        }
        while let Some(k) = term.keys.pop_front() {
            m.key(k.code, k.pressed);
        }
        if boot_button.is_high() {
            boot_held = None;
            boot_used = false;
        } else if !boot_used
            && boot_held.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(BOOT_HOLD_MS)
        {
            boot_used = true;
            info!("BOOT button: USB drive mode");
            term.commands.push_back(Command::UsbDrive);
        }
        let mut reset = false;
        while let Some(c) = term.commands.pop_front() {
            match c {
                Command::ToggleView => {
                    view = match view {
                        View::Fit => View::Crop { x: 0, y: 272 },
                        View::Crop { .. } => View::Fit,
                    };
                    critical_section::with(|cs| {
                        if let Some(pkt) = DISPLAY_PKT.borrow(cs).borrow_mut().as_mut() {
                            pkt.video.update_from_bus(&m.bus);
                            pkt.view = view;
                            pkt.rotate180 = rotate180;
                            pkt.tone = tone;
                        }
                    });
                    NEED_SNAPSHOT.store(false, Ordering::Release);
                    FORCE_DRAW.store(true, Ordering::Release);
                }
                Command::Pan(dx, dy) => {
                    view = view.pan(dx, dy, render::screen_size(&m.bus), (display::W as u32, display::H as u32));
                    critical_section::with(|cs| {
                        if let Some(pkt) = DISPLAY_PKT.borrow(cs).borrow_mut().as_mut() {
                            pkt.video.update_from_bus(&m.bus);
                            pkt.view = view;
                            pkt.rotate180 = rotate180;
                            pkt.tone = tone;
                        }
                    });
                    NEED_SNAPSHOT.store(false, Ordering::Release);
                    FORCE_DRAW.store(true, Ordering::Release);
                }
                Command::DumpText => {
                    say("\r\n");
                    for (i, l) in render::scrape_text(&m.bus, 96, 32).iter().enumerate() {
                        if !l.is_empty() {
                            say(&format!("{:2}|{}\r\n", i, l));
                        }
                    }
                }
                Command::Stats => {
                    dump_boot_log();
                    // Tenths of seconds. (Formatting floating point numbers
                    // would add 16 KB of code.)
                    let (emulated, real) = (m.cycles() / 1_000_000, boot.elapsed().as_millis() / 100);
                    say(&format!(
                        "frames {} cycles {} ({}.{} s emulated in {}.{} s), pc {:06X}, fdc sectors {}, opm_keyons {}, adpcm_bytes {}, audio {}Hz, usb_audio={}, iso_pkts={}, underruns={}, iso_resets={}, skips={}, heap free {}, pace {}\r\n",
                        frames,
                        m.cycles(),
                        emulated / 10,
                        emulated % 10,
                        real / 10,
                        real % 10,
                        m.cpu.pc,
                        m.bus.fdc.sectors_read,
                        m.bus.opm.keyon_count,
                        m.bus.adpcm.bytes_played,
                        AUDIO_HZ,
                        usb_composite::USB_AUDIO_STREAMING.load(Ordering::Relaxed) as u8,
                        usb_composite::USB_ISO_PACKETS.load(Ordering::Relaxed),
                        usb_composite::USB_ISO_UNDERRUNS.load(Ordering::Relaxed),
                        usb_composite::USB_ISO_RESETS.load(Ordering::Relaxed),
                        CORE1_AUDIO_SKIPS.load(Ordering::Relaxed),
                        esp_alloc::HEAP.free(),
                        if pace_10mhz { "10MHz" } else { "MAX" }
                    ));
                }
                Command::TogglePace => {
                    pace_10mhz = !pace_10mhz;
                    pace_origin_time = Instant::now();
                    pace_origin_cycles = m.cycles();
                    say(if pace_10mhz {
                        "\r\n[speed] 10 MHz cap ON (Ctrl+] p for max)\r\n"
                    } else {
                        "\r\n[speed] full speed / MAX (Ctrl+] p for 10 MHz)\r\n"
                    });
                }
                Command::Rotate => {
                    rotate180 = !rotate180;
                    critical_section::with(|cs| {
                        if let Some(pkt) = DISPLAY_PKT.borrow(cs).borrow_mut().as_mut() {
                            pkt.video.update_from_bus(&m.bus);
                            pkt.view = view;
                            pkt.rotate180 = rotate180;
                            pkt.tone = tone;
                        }
                    });
                    NEED_SNAPSHOT.store(false, Ordering::Release);
                    FORCE_DRAW.store(true, Ordering::Release);
                }
                Command::Tone => {
                    tone = (tone + 1) % display::TONES;
                    say(&format!(
                        "\r\n[color] 色の調子 {}/{}: {}\r\n",
                        tone + 1,
                        display::TONES,
                        ["もとの色", "めりはりを変える", "めりはりを変えて、色を濃くする"][tone as usize]
                    ));
                }
                Command::Reset => reset = true,
                Command::NextDisk | Command::UsbDrive
                    if unsaved(m) > 0 && warned.is_none_or(|t| t.elapsed() > Duration::from_secs(20)) =>
                {
                    warned = Some(Instant::now());
                    say(&format!(
                        "\r\n[disk] フロッピーに書かれた {} KB が、まだ保存されていません。\r\n\
                         [disk] 残すとき: Ctrl+] w で保存してから、もう一度。消えてよいとき: このまま、もう一度。\r\n",
                        unsaved(m) / 1024
                    ));
                }
                Command::NextDisk => {
                    warned = None;
                    if disks.len() < 2 {
                        say("\r\n[disk] ほかのフロッピーのファイルがありません\r\n");
                    } else {
                        first_disk = (first_disk + 1) % disks.len();
                        insert_floppies(m, &fs, &disks, first_disk);
                        say(&format!("\r\n[disk] {} に入れ替えて、リセットします\r\n", disks[first_disk]));
                        reset = true;
                    }
                }
                Command::SaveDisks => {
                    let bytes = unsaved(m);
                    if bytes == 0 {
                        say("\r\n[disk] 保存するものはありません\r\n");
                    } else {
                        say(&format!("\r\n[disk] {} KB を保存しています。電源を切らないでください\r\n", bytes / 1024));
                        // Let the text out before core 1 has to wait.
                        Delay::new().delay_millis(50);
                        let t = Instant::now();
                        let mut ok = true;
                        for drive in 0..2 {
                            if let Some(f) = m.floppy(drive) {
                                ok &= f.save();
                            }
                        }
                        let ms = t.elapsed().as_millis();
                        if ok {
                            say(&format!("[disk] 保存しました（{}.{:02} 秒）\r\n", ms / 1000, ms % 1000 / 10));
                        } else {
                            say("[disk] 保存できないところがありました（変更は、電源を切るまで残っています）\r\n");
                        }
                    }
                }
                Command::UsbDrive => {
                    say("\r\n[usb] USB ドライブに切り替えます。パソコンで取り出すと、X68000 に戻ります\r\n");
                    Delay::new().delay_millis(150);
                    drive::request();
                }
                Command::Bootloader => {
                    say("\r\n[boot] Entering ROM download mode (0x303a:0x1001)...\r\n");
                    Delay::new().delay_millis(150);
                    usb_composite::enter_download_mode();
                }
                Command::TestTone => {
                    let on = !usb_composite::USB_TEST_TONE.load(Ordering::Relaxed);
                    usb_composite::USB_TEST_TONE.store(on, Ordering::Relaxed);
                    say(if on {
                        "\r\n[audio] 500 Hz test tone ON (Ctrl+] a for X68000 audio)\r\n"
                    } else {
                        "\r\n[audio] X68000 live audio ON (Ctrl+] a for 500 Hz test tone)\r\n"
                    });
                }
                Command::Help => say(terminal::HELP),
            }
        }
        if reset {
            m.reset();
            critical_section::with(|cs| {
                if let Some(h) = AUDIO_HANDOFF.borrow(cs).borrow_mut().as_mut() {
                    h.reset_gen = h.reset_gen.wrapping_add(1);
                    h.target_cycle = m.cycles();
                    h.opm_events.clear();
                    h.adpcm_events.clear();
                }
            });
            AUDIO_HANDOFF_READY.store(true, Ordering::Release);
            // Measure again from the reset (`bench:` comes 1500 frames later).
            frames = 0;
            prof = None;
            pace_origin_time = Instant::now();
            pace_origin_cycles = m.cycles();
        }

        let t_run = Instant::now();
        m.run_frame(2_000_000);
        let run_us = t_run.elapsed().as_micros();
        let t_aud = Instant::now();
        let now_cyc = m.cycles();
        m.bus.sync_adpcm(now_cyc);
        critical_section::with(|cs| {
            if let Some(h) = AUDIO_HANDOFF.borrow(cs).borrow_mut().as_mut() {
                h.target_cycle = now_cyc;
                for ev in m.bus.opm.reg_events.drain(..) {
                    if h.opm_events.len() < 2048 {
                        h.opm_events.push(ev);
                    }
                }
                for ev in m.bus.adpcm.pcm_events.drain(..) {
                    if h.adpcm_events.len() < 4096 {
                        h.adpcm_events.push(ev);
                    }
                }
            } else {
                m.bus.opm.reg_events.clear();
                m.bus.adpcm.pcm_events.clear();
            }
        });
        AUDIO_HANDOFF_READY.store(true, Ordering::Release);
        let audio_us = t_aud.elapsed().as_micros();
        frames += 1;
        if let Some(p) = prof.as_mut() {
            p.run_us += run_us;
            p.audio_us += audio_us;
        }

        let cur_size = render::screen_size(&m.bus);
        if cur_size != last_screen_size {
            last_screen_size = cur_size;
            view = if cur_size.0 <= 512 { View::Fit } else { View::Crop { x: 0, y: 272 } };
            FORCE_DRAW.store(true, Ordering::Release);
        }

        if let (Some(s), Some(_)) = (scene.as_mut(), video_since) {
            let t = Instant::now();
            if VIDEO_LOST.swap(false, Ordering::AcqRel) {
                s.renew();
            }
            s.stuck = VIDEO_STUCK.load(Ordering::Relaxed) as u16;
            if s.frame(&mut m.bus, picture_time()) {
                sent += 1;
            } else {
                left_out += 1;
            }
            let us = t.elapsed().as_micros();
            pack_us += us;
            pack_max = pack_max.max(us);
        }

        if NEED_SNAPSHOT.load(Ordering::Acquire) {
            let t_draw = Instant::now();
            if STEADY.load(Ordering::Acquire) && m.bus.sprite_split_count == 0 {
                // Programs swap their pages right after a frame has ended:
                // 1.2 ms later that is done, and nothing on the screen changes
                // until the next one.
                m.run_until(m.cycles() + 12_000);
            }
            critical_section::with(|cs| {
                if let Some(pkt) = DISPLAY_PKT.borrow(cs).borrow_mut().as_mut() {
                    pkt.video.update_from_bus(&m.bus);
                    pkt.view = view;
                    pkt.rotate180 = rotate180;
                    pkt.tone = tone;
                }
            });
            NEED_SNAPSHOT.store(false, Ordering::Release);
            let draw_us = t_draw.elapsed().as_micros();
            if let Some(p) = prof.as_mut() {
                p.draw_us += draw_us;
                p.draw_count += 1;
            }
        }

        if let Some(p) = prof.as_mut() {
            let cur = extmem::CacheSnap::read();
            p.cache.add_delta(p.last_cache, cur);
            p.last_cache = cur;
        }

        if pace_10mhz {
            // Real X68000 = 10 MHz = 10 cycles per microsecond.
            let emu_us = m.cycles().saturating_sub(pace_origin_cycles) / 10;
            let real_us = pace_origin_time.elapsed().as_micros();
            if emu_us > real_us {
                let wait_us = (emu_us - real_us).min(50_000);
                pace_delay.delay_micros(wait_us as u32);
                if let Some(p) = prof.as_mut() {
                    p.wait_us += wait_us;
                }
            } else if real_us > emu_us + 30_000 {
                // Fell behind (e.g. after boot/probes/stats): re-anchor so we don't burst-catch-up.
                pace_origin_time = Instant::now();
                pace_origin_cycles = m.cycles();
                if let Some(p) = prof.as_mut() {
                    p.late += 1;
                }
            }
        }

        // Speed under the same condition as `x68k-pc --bench`: frames
        // 900..1500 after power on or Ctrl+] r (Human68k waiting at A>),
        // screen updates included.
        if frames == 900 || frames == 3600 || frames == 4800 || frames == 6900 {
            CORE1_AUDIO_PEAK.store(0, Ordering::Relaxed);
            CORE1_SPENT.iter().for_each(|t| t.store(0, Ordering::Relaxed));
            for t in [&CORE1_AUDIO_HELD, &usb_composite::USB_LONGEST_GAP, &usb_composite::USB_LONG_GAPS] {
                t.store(0, Ordering::Relaxed);
            }
            prof = Some(ProfState {
                start: Instant::now(),
                start_cycles: m.cycles(),
                start_wakeups: m.bus.stats.event_wakeups,
                start_idle: m.cpu.idle_cycles(),
                late: 0,
                start_c1_draws: CORE1_DRAWS.load(Ordering::Relaxed),
                start_c1_draw_ms: CORE1_DRAW_MS_TOTAL.load(Ordering::Relaxed),
                start_opm_keyons: m.bus.opm.keyon_count,
                start_adpcm_bytes: m.bus.adpcm.bytes_played,
                start_audio_samples: CORE1_AUDIO_SAMPLES.load(Ordering::Relaxed),
                start_iso_packets: usb_composite::USB_ISO_PACKETS.load(Ordering::Relaxed),
                run_us: 0,
                audio_us: 0,
                draw_us: 0,
                wait_us: 0,
                draw_count: 0,
                last_cache: extmem::CacheSnap::read(),
                cache: extmem::CacheAcc::default(),
            });
        }
        if frames == 1500 {
            if let Some(p) = prof.take() {
                log_bench_window("bench", "prof", "900-1500", &m, p, pace_10mhz);
                // The last line of the text screen shows whether A> is there.
                let text = render::scrape_text(&m.bus, 96, 32);
                let last = text.iter().rev().find(|l| !l.is_empty()).cloned().unwrap_or_default();
                info!("bench: LCD {} MHz, last text line \"{}\"", LCD_MHZ, last.trim_end());
                let (ic_ctrl, dc_ctrl, misc_ctrl) = extmem::ctrl_regs();
                info!(
                    "prof: cache ICACHE_CTRL=0x{:08x} DCACHE_CTRL=0x{:08x} MISC=0x{:08x}",
                    ic_ctrl, dc_ctrl, misc_ctrl
                );
                log_ptrs(m);
            }
        }
        if frames == 4200 {
            if let Some(p) = prof.take() {
                log_bench_window("bench2", "prof2", "3600-4200", &m, p, pace_10mhz);
            }
        }
        if frames == 5400 {
            if let Some(p) = prof.take() {
                log_bench_window("bench3", "prof3", "4800-5400", &m, p, pace_10mhz);
            }
        }
        if frames == 7500 {
            if let Some(p) = prof.take() {
                log_bench_window("bench4", "prof4", "6900-7500", &m, p, pace_10mhz);
            }
        }
        if stat_time.elapsed() >= Duration::from_secs(5) {
            let ms = stat_time.elapsed().as_millis();
            let cyc = m.cycles() - stat_cycles;
            debug!("frames {} pc {:06X} speed {} kHz", frames, m.cpu.pc, cyc / ms.max(1));
            stat_time = Instant::now();
            stat_cycles = m.cycles();
        }
    }
}

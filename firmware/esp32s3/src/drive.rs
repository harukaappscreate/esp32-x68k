//! USB drive mode: the board shows the x68k partition to a computer as a
//! USB drive, so that ROMs and floppy images can be copied onto it.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! This mode does not run together with the emulator: two computers would
//! change the same files. It is entered with a software reset (`request`),
//! with the BOOT button during the start-up, or when the emulator cannot start
//! for lack of files. Core 1 is not started. When the computer ejects the drive, the
//! board restarts as an X68000.

use alloc::boxed::Box;
use alloc::rc::Rc;
use core::cell::RefCell;
use core::sync::atomic::Ordering;
use esp_hal::delay::Delay;
use esp_hal::gpio::Input;
use esp_hal::system::software_reset;
use esp_hal::time::{Duration, Instant};
use esp_hal::usb::otg::embassy_usb_device::{Config, Driver};
use esp_hal::usb::otg::Usb;
use flashfs::{Storage, Volume};
use log::{error, info};
use usbdrive::cache::{Cache, Flush};
use usbdrive::device::UsbDrive;
use usbdrive::disk::Disk;

use crate::display::{Lcd, W};
use crate::messages::{self, Message};
use crate::storage::{Raw, Shared};
use crate::usb_composite;

/// 4 KB sectors kept in PSRAM until they are stored (6 MB).
const SLOTS: usize = 1536;
/// How long BOOT must be held to erase a drive that cannot be read.
const HOLD_MS: u64 = 3000;

const BACK: u16 = 0x0008; // very dark blue
const WHITE: u16 = 0xFFFF;
const GREY: u16 = 0xBDF7;
const YELLOW: u16 = 0xFFE0;
const GREEN: u16 = 0x07E0;
const RED: u16 = 0xF800;
const DARK_RED: u16 = 0xB000;

// ---------------------------------------------------------------------------
// The wish to start in this mode, kept across a software reset.

const REQUEST: u32 = 0x5553_4244;

/// Cleared at power on and by the reset button.
#[esp_hal::ram(unstable(rtc_fast, persistent))]
static mut BOOT_REQUEST: u32 = 0;

/// Was this start asked for by `request`? The wish is forgotten at once, so
/// that a reset leads back to the emulator.
pub fn take_request() -> bool {
    let p = core::ptr::addr_of_mut!(BOOT_REQUEST);
    unsafe {
        let wanted = p.read_volatile() == REQUEST;
        p.write_volatile(0);
        wanted
    }
}

/// Restart as a USB drive.
pub fn request() -> ! {
    if usb_composite::USB_CDC_ACTIVE.load(Ordering::Acquire) {
        usb_composite::leave_bus();
    }
    unsafe { core::ptr::addr_of_mut!(BOOT_REQUEST).write_volatile(REQUEST) };
    software_reset()
}

// ---------------------------------------------------------------------------

/// Why this mode is running.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    Asked,
    /// The emulator needs IPLROM.DAT.
    NoRom,
    /// No FAT16 volume in the partition.
    NoVolume,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Nothing,
    /// No message.
    Quiet,
    Waiting,
    Ready,
    Saving,
    Saved,
    Failed,
}

struct Panel<'a> {
    lcd: &'a mut Lcd<'static>,
    screen: Screen,
    bar: usize,
}

const STATUS_Y: usize = 168;
const BAR_Y: usize = 208;
const BAR_X: usize = 16;
const BAR_W: usize = W - 2 * BAR_X;

impl Panel<'_> {
    fn line(&mut self, y: usize, m: &Message, colour: u16) {
        self.lcd.text(16, y, m, 1, colour, BACK);
    }

    fn explain(&mut self, reason: Reason) {
        self.lcd.fill(BACK);
        self.lcd.text(16, 12, &messages::TITLE, 2, WHITE, BACK);
        match reason {
            Reason::NoRom => self.line(54, &messages::NO_ROM, YELLOW),
            Reason::NoVolume => {
                self.line(54, &messages::NO_VOLUME, YELLOW);
                self.line(84, &messages::HOLD_BOOT, WHITE);
                self.line(108, &messages::ALL_LOST, WHITE);
            }
            Reason::Asked => {}
        }
        if reason != Reason::NoVolume {
            self.line(84, &messages::APPEARS, WHITE);
            self.line(108, &messages::PUT_FILES, WHITE);
            self.line(132, &messages::TAKE_OUT, WHITE);
        }
        self.screen = Screen::Nothing;
    }

    fn status(&mut self, m: &Message, fg: u16, bg: u16) {
        self.lcd.rect(0, STATUS_Y - 8, W, 32, bg);
        self.lcd.text((W - m.width as usize) / 2, STATUS_Y, m, 1, fg, bg);
    }

    fn show(&mut self, screen: Screen) {
        if screen == self.screen {
            return;
        }
        self.screen = screen;
        self.lcd.rect(BAR_X, BAR_Y, BAR_W, 8, BACK);
        self.bar = 0;
        match screen {
            Screen::Nothing => {}
            Screen::Quiet => self.lcd.rect(0, STATUS_Y - 8, W, 32, BACK),
            Screen::Waiting => self.status(&messages::WAITING, GREY, BACK),
            Screen::Ready => self.status(&messages::READY, GREEN, BACK),
            Screen::Saving => self.status(&messages::SAVING, WHITE, DARK_RED),
            Screen::Saved => self.status(&messages::SAVED, GREEN, BACK),
            Screen::Failed => self.status(&messages::FAILED, WHITE, RED),
        }
    }

    /// `done` of `all` is stored.
    fn progress(&mut self, done: usize, all: usize) {
        let w = done * BAR_W / all.max(1);
        if w > self.bar {
            self.lcd.rect(BAR_X + self.bar, BAR_Y, w - self.bar, 8, GREEN);
            self.bar = w;
        }
    }
}

fn restart(panel: &mut Panel<'_>, as_drive: bool) -> ! {
    panel.show(Screen::Nothing);
    panel.status(if as_drive { &messages::FORMATTING } else { &messages::STARTING }, WHITE, BACK);
    usb_composite::leave_bus();
    // Long enough for the computer to notice.
    Delay::new().delay_millis(500);
    if as_drive {
        request();
    }
    software_reset()
}

/// Make the next packet of an endpoint DATA0 (SD0PID in DIEPCTL / DOEPCTL).
fn reset_toggle(ep: u8) {
    let base = if ep & 0x80 != 0 { 0x6008_0900 } else { 0x6008_0B00 };
    let ctl = (base + 0x20 * (ep & 0x0F) as usize) as *mut u32;
    critical_section::with(|_| unsafe { ctl.write_volatile(ctl.read_volatile() | 1 << 28) });
}

/// Write an empty volume and store it.
fn format(cache: &mut Cache<Raw>) -> bool {
    let size = cache.size();
    let serial = Instant::now().duration_since_epoch().as_micros() as u32;
    if !flashfs::flash::format(cache, size, serial) {
        return false;
    }
    loop {
        match cache.flush_step() {
            Flush::Clean => return cache.failures == 0,
            Flush::Stored(_) | Flush::Failed(_) => {}
        }
    }
}

pub fn run(lcd: &mut Lcd<'static>, part: Shared, usb: Usb<'static>, boot: &Input<'_>, mut reason: Reason) -> ! {
    info!("USB drive mode ({:?})", reason);
    let mut panel = Panel { lcd, screen: Screen::Nothing, bar: 0 };
    let mut cache = Cache::new(Raw(part), SLOTS);
    if Volume::mount(&mut cache).is_err() {
        reason = Reason::NoVolume;
        // Flash that was never written holds nothing that could get lost.
        let mut first = Box::new([0u8; 32768]);
        if cache.read(0, &mut first[..]) && first.iter().all(|&b| b == 0xFF) {
            panel.lcd.fill(BACK);
            panel.status(&messages::FORMATTING, WHITE, BACK);
            info!("blank partition: writing an empty volume");
            if format(&mut cache) {
                reason = Reason::NoRom;
            } else {
                error!("formatting failed");
            }
        }
    }
    panel.explain(reason);

    let disk = Rc::new(RefCell::new(Disk::new(cache)));
    let mut device =
        UsbDrive::new(Driver::new(usb, usb_composite::ep_out_buf(), Config::default()), disk.clone(), reset_toggle);
    // From now on the log goes nowhere but into RAM.
    usb_composite::USB_CDC_ACTIVE.store(true, Ordering::Release);

    let start = Instant::now();
    let mut written = false;
    // BOOT may still be held from the start; that does not count.
    let mut pressed: Option<Instant> = None;
    let mut released = false;
    loop {
        device.poll();
        let status = disk.borrow_mut().poll(start.elapsed().as_millis());
        written |= status.unsaved > 0;
        if status.unsaved > 0 {
            panel.show(Screen::Saving);
            panel.progress(status.peak - status.unsaved, status.peak);
        } else if status.failures > 0 {
            panel.show(Screen::Failed);
        } else if written {
            panel.show(Screen::Saved);
        } else if device.configured() && reason != Reason::NoVolume {
            panel.show(Screen::Ready);
        } else if device.configured() {
            panel.show(Screen::Quiet);
        } else {
            panel.show(Screen::Waiting);
        }
        if status.ejected && status.unsaved == 0 {
            // Let the last answer reach the computer, and the panel be read.
            let end = Instant::now();
            while end.elapsed() < Duration::from_millis(700) {
                device.poll();
            }
            restart(&mut panel, false);
        }
        if boot.is_high() {
            released = true;
            pressed = None;
        } else if released && reason == Reason::NoVolume {
            let since = *pressed.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_millis(HOLD_MS) {
                panel.show(Screen::Nothing);
                panel.status(&messages::FORMATTING, WHITE, BACK);
                let ok = format(&mut disk.borrow_mut().cache);
                if ok {
                    restart(&mut panel, true);
                }
                panel.show(Screen::Failed);
                released = false;
            }
        }
    }
}

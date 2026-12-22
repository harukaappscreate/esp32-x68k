//! USB 2.0 Full-Speed Composite Device: CDC-ACM Serial + UAC 1.0 Audio IN.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Runs on the ESP32-S3 native USB-OTG FS peripheral (GPIO20 D+, GPIO19 D-).
//! Exposes:
//! - Function 1 (Interfaces 0 & 1): CDC-ACM Serial (`X68000 ESP32-S3`) for
//!   keyboard input, start-up/bench logs, and `Ctrl+] b` / 1200-baud bootloader
//!   entry.
//! - Function 2 (Interfaces 2 & 3): UAC 1.0 Audio Streaming IN
//!   (`X68000 Audio`, 32 kHz 16-bit stereo PCM, Line Connector -> USB Streaming)
//!   so macOS plays live X68000 audio via QuickTime Player / CoreAudio.

use alloc::boxed::Box;
use alloc::rc::Rc;
use core::cell::{Cell, RefCell};
use core::future::Future;
use core::pin::{pin, Pin};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use core::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
use critical_section::Mutex;
use embassy_usb_driver::{Bus as _, Driver as _, EndpointAddress, EndpointError, EndpointType, Event};
use esp_hal::delay::Delay;
use esp_hal::time::{Duration, Instant};
use esp_hal::usb::otg::embassy_usb_device::{Bus, Config, Driver};
use esp_hal::usb::otg::Usb;
use x68k_frontend::capture::Chunks;

pub const SAMPLE_RATE: u32 = 32_000;
const PCM_CAP_FRAMES: usize = 2048; // 64 ms at 32 kHz

const EP_CDC_INT: u8 = 0x81;
const EP_CDC_OUT: u8 = 0x02;
const EP_CDC_IN: u8 = 0x82;
const EP_AUDIO_IN: u8 = 0x83;
const AUDIO_MPS: u16 = 128; // exact 32 stereo 16-bit frames/ms at 32 kHz

// ---------------------------------------------------------------------------
// Shared flags and ring buffers (Core 0 <-> Core 1)

/// Set to `true` once Core 1 takes over USB; stops `Logger`/`say` from writing
/// to the disconnected USB-Serial-JTAG peripheral.
pub static USB_CDC_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Mirrors whether the host selected UAC 1.0 Alt 1 (active audio streaming).
pub static USB_AUDIO_STREAMING: AtomicBool = AtomicBool::new(false);
/// Toggle a pure 500 Hz sine wave directly in the ISO IN packetizer.
pub static USB_TEST_TONE: AtomicBool = AtomicBool::new(false);
/// Set on a CDC 1200-baud DTR-drop touch to trigger ROM download mode.
pub static USB_BOOTLOADER_REQ: AtomicBool = AtomicBool::new(false);
/// Diagnostic counters.
pub static USB_ISO_PACKETS: AtomicU32 = AtomicU32::new(0);
pub static USB_ISO_UNDERRUNS: AtomicU32 = AtomicU32::new(0);
pub static USB_ISO_RESETS: AtomicU32 = AtomicU32::new(0);
/// The longest time between two polls, in cycles, and how many were so long
/// that a packet of the sound may have missed its millisecond.
pub static USB_LONGEST_GAP: AtomicU32 = AtomicU32::new(0);
pub static USB_LONG_GAPS: AtomicU32 = AtomicU32::new(0);
/// 0.9 ms at 240 MHz.
const LONG_GAP: u32 = 216_000;
/// How often the way from the computer was opened again (`watch_out`).
pub static USB_OUT_REPAIRS: AtomicU32 = AtomicU32::new(0);
/// Packets received on the serial port.
pub static USB_OUT_PACKETS: AtomicU32 = AtomicU32::new(0);

/// 64-entry sine wave LUT (amplitude ±6000); 32,000 Hz / 64 = exact 500 Hz.
const SINE64: [i16; 64] = [
        0,   588,  1171,  1742,  2296,  2828,  3333,  3806,
     4243,  4638,  4989,  5292,  5543,  5742,  5885,  5971,
     6000,  5971,  5885,  5742,  5543,  5292,  4989,  4638,
     4243,  3806,  3333,  2828,  2296,  1742,  1171,   588,
        0,  -588, -1171, -1742, -2296, -2828, -3333, -3806,
    -4243, -4638, -4989, -5292, -5543, -5742, -5885, -5971,
    -6000, -5971, -5885, -5742, -5543, -5292, -4989, -4638,
    -4243, -3806, -3333, -2828, -2296, -1742, -1171,  -588,
];

const CDC_TX_CAP: usize = 4096;
const CDC_RX_CAP: usize = 256;

struct ByteRing<const N: usize> {
    buf: [u8; N],
    head: usize,
    tail: usize,
    len: usize,
}

impl<const N: usize> ByteRing<N> {
    const fn new() -> Self {
        Self { buf: [0; N], head: 0, tail: 0, len: 0 }
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn push(&mut self, b: u8) {
        if self.len == N {
            // Drop oldest byte so the newest data/logs survive.
            self.tail = (self.tail + 1) % N;
            self.len -= 1;
        }
        self.buf[self.head] = b;
        self.head = (self.head + 1) % N;
        self.len += 1;
    }

    fn push_slice(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.push(b);
        }
    }

    fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let b = self.buf[self.tail];
        self.tail = (self.tail + 1) % N;
        self.len -= 1;
        Some(b)
    }

    fn pop_slice(&mut self, dst: &mut [u8]) -> usize {
        let n = self.len.min(dst.len());
        for slot in &mut dst[..n] {
            *slot = self.buf[self.tail];
            self.tail = (self.tail + 1) % N;
        }
        self.len -= n;
        n
    }
}

static CDC_TX: Mutex<RefCell<ByteRing<CDC_TX_CAP>>> = Mutex::new(RefCell::new(ByteRing::new()));
static CDC_RX: Mutex<RefCell<ByteRing<CDC_RX_CAP>>> = Mutex::new(RefCell::new(ByteRing::new()));
static CDC_TX_NONEMPTY: AtomicBool = AtomicBool::new(false);

pub fn cdc_write(bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    critical_section::with(|cs| {
        if let Ok(mut tx) = CDC_TX.borrow(cs).try_borrow_mut() {
            tx.push_slice(bytes);
            CDC_TX_NONEMPTY.store(true, Ordering::Release);
        }
    });
}

pub fn cdc_read_byte() -> Option<u8> {
    critical_section::with(|cs| CDC_RX.borrow(cs).try_borrow_mut().ok()?.pop())
}

fn cdc_tx_is_empty() -> bool {
    !CDC_TX_NONEMPTY.load(Ordering::Acquire)
}

fn cdc_tx_pop(dst: &mut [u8]) -> usize {
    if !CDC_TX_NONEMPTY.load(Ordering::Acquire) {
        return 0;
    }
    critical_section::with(|cs| {
        CDC_TX
            .borrow(cs)
            .try_borrow_mut()
            .map(|mut tx| {
                let n = tx.pop_slice(dst);
                CDC_TX_NONEMPTY.store(!tx.is_empty(), Ordering::Release);
                n
            })
            .unwrap_or(0)
    })
}

fn cdc_rx_push(bytes: &[u8]) {
    critical_section::with(|cs| {
        if let Ok(mut rx) = CDC_RX.borrow(cs).try_borrow_mut() {
            rx.push_slice(bytes);
        }
    });
}

// ---------------------------------------------------------------------------
// ROM download boot (easy re-flashing without holding buttons)

/// Disconnect USB-OTG and return the USB PHY to USB-Serial-JTAG.
pub fn leave_bus() {
    const OTG_DCTL: *mut u32 = 0x6008_0804 as *mut u32;
    const RTC_CNTL_USB_CONF: *mut u32 = 0x6000_8120 as *mut u32;

    unsafe {
        // Soft-disconnect USB-OTG so macOS notices the unplug cleanly.
        let dctl = OTG_DCTL.read_volatile();
        OTG_DCTL.write_volatile(dctl | (1 << 1)); // SDIS
    }
    Delay::new().delay_millis(50);

    unsafe {
        // Clear SW_HW_USB_PHY_SEL (bit 20) and SW_USB_PHY_SEL (bit 19) so ROM
        // comes back on USB-Serial-JTAG (0x303a:0x1001).
        let usb_conf = RTC_CNTL_USB_CONF.read_volatile();
        RTC_CNTL_USB_CONF.write_volatile(usb_conf & !((1 << 19) | (1 << 20)));
    }
}

/// Leave the USB bus, set `RTC_CNTL_OPTION1.FORCE_DOWNLOAD_BOOT`, and
/// software-reset into the ROM loader.
pub fn enter_download_mode() -> ! {
    const RTC_CNTL_OPTION1: *mut u32 = 0x6000_812C as *mut u32;

    leave_bus();
    unsafe {
        // Force entry into ROM download mode on next reset.
        let opt1 = RTC_CNTL_OPTION1.read_volatile();
        RTC_CNTL_OPTION1.write_volatile(opt1 | 1);
    }
    esp_hal::system::software_reset()
}

// ---------------------------------------------------------------------------
// Local stereo PCM ring buffer (Core 1 only)

/// Internal static SRAM buffers for USB OUT packets and stereo PCM ring.
static mut EP_OUT_BUF: [u8; 256] = [0; 256];

/// Receive buffer for the USB driver. Only one USB device runs at a time
/// (this one, or the one in `drive`); call this once.
pub fn ep_out_buf() -> &'static mut [u8] {
    unsafe { &mut *core::ptr::addr_of_mut!(EP_OUT_BUF) }
}

static mut PCM_BUF: [i16; PCM_CAP_FRAMES * 2] = [0; PCM_CAP_FRAMES * 2];

pub struct PcmRing {
    /// Interleaved L, R stereo `i16` samples in internal static SRAM.
    buf: &'static mut [i16],
    head: usize,
    tail: usize,
    len_frames: usize,
}

impl PcmRing {
    pub fn new() -> Self {
        let buf = unsafe { &mut *core::ptr::addr_of_mut!(PCM_BUF) };
        buf.fill(0);
        Self { buf, head: 0, tail: 0, len_frames: 0 }
    }

    #[inline]
    pub fn len_frames(&self) -> usize {
        self.len_frames
    }

    #[inline]
    pub fn free_frames(&self) -> usize {
        PCM_CAP_FRAMES - self.len_frames
    }

    pub fn clear(&mut self) {
        self.head = 0;
        self.tail = 0;
        self.len_frames = 0;
    }

    pub fn push_interleaved(&mut self, samples: &[i16]) {
        let frames = samples.len() / 2;
        for i in 0..frames {
            if self.len_frames == PCM_CAP_FRAMES {
                break;
            }
            let idx = self.head * 2;
            self.buf[idx] = samples[i * 2];
            self.buf[idx + 1] = samples[i * 2 + 1];
            self.head = (self.head + 1) % PCM_CAP_FRAMES;
            self.len_frames += 1;
        }
    }

    /// Drop up to `frames` stereo frames.
    pub fn skip(&mut self, frames: usize) {
        let n = frames.min(self.len_frames);
        self.tail = (self.tail + n) % PCM_CAP_FRAMES;
        self.len_frames -= n;
    }

    /// Pop up to `frames` stereo frames into `dst` (little-endian `i16` pairs).
    /// Returns the number of real frames popped; any remainder is zero-padded.
    fn pop_le_bytes(&mut self, frames: usize, dst: &mut [u8]) -> usize {
        let got = self.len_frames.min(frames);
        for i in 0..got {
            let idx = self.tail * 2;
            let l = self.buf[idx].to_le_bytes();
            let r = self.buf[idx + 1].to_le_bytes();
            let o = i * 4;
            dst[o] = l[0];
            dst[o + 1] = l[1];
            dst[o + 2] = r[0];
            dst[o + 3] = r[1];
            self.tail = (self.tail + 1) % PCM_CAP_FRAMES;
        }
        self.len_frames -= got;
        if got < frames {
            dst[got * 4..frames * 4].fill(0);
        }
        got
    }
}

// ---------------------------------------------------------------------------
// USB 2.0 Full-Speed Composite Descriptors

const DEVICE_DESC: [u8; 18] = [
    18,         // bLength
    0x01,       // bDescriptorType (Device)
    0x00, 0x02, // bcdUSB 2.00
    0xEF,       // bDeviceClass (Misc / IAD)
    0x02,       // bDeviceSubClass (Common)
    0x01,       // bDeviceProtocol (IAD)
    64,         // bMaxPacketSize0
    0x3A, 0x30, // idVendor  0x303A (Espressif)
    0x02, 0x40, // idProduct 0x4002
    0x00, 0x01, // bcdDevice 1.00
    1,          // iManufacturer
    2,          // iProduct
    3,          // iSerialNumber
    1,          // bNumConfigurations
];

const CONFIG_DESC: [u8; 174] = [
    // Configuration descriptor (9 B)
    9, 0x02, 174, 0x00, 4, 1, 0, 0x80, 250,

    // ===== Function 1: CDC-ACM Serial (66 B) =====
    // IAD (8 B): interfaces 0..2
    8, 0x0B, 0, 2, 0x02, 0x02, 0x01, 0,
    // Interface 0: CDC Control (9 B)
    9, 0x04, 0, 0, 1, 0x02, 0x02, 0x01, 0,
    // CDC Header Functional Descriptor (5 B)
    5, 0x24, 0x00, 0x10, 0x01,
    // CDC Call Management Functional Descriptor (5 B)
    5, 0x24, 0x01, 0x00, 0x01,
    // CDC ACM Functional Descriptor (4 B)
    4, 0x24, 0x02, 0x02,
    // CDC Union Functional Descriptor (5 B)
    5, 0x24, 0x06, 0x00, 0x01,
    // EP1 IN Interrupt (7 B)
    7, 0x05, EP_CDC_INT, 0x03, 8, 0, 255,
    // Interface 1: CDC Data (9 B)
    9, 0x04, 1, 0, 2, 0x0A, 0x00, 0x00, 0,
    // EP2 OUT Bulk (7 B)
    7, 0x05, EP_CDC_OUT, 0x02, 64, 0, 0,
    // EP2 IN Bulk (7 B)
    7, 0x05, EP_CDC_IN, 0x02, 64, 0, 0,

    // ===== Function 2: UAC 1.0 Audio Streaming IN (99 B) =====
    // IAD (8 B): interfaces 2..4, iFunction = 4 ("X68000 Audio")
    8, 0x0B, 2, 2, 0x01, 0x00, 0x00, 4,
    // Interface 2: Audio Control (9 B)
    9, 0x04, 2, 0, 0, 0x01, 0x01, 0x00, 4,
    // Class-Specific AC Interface Header (9 B), wTotalLength = 9 + 12 + 9 = 30
    9, 0x24, 0x01, 0x00, 0x01, 30, 0x00, 1, 3,
    // Input Terminal (12 B): ID 1, Line Connector (0x0603), 2 ch L+R
    12, 0x24, 0x02, 1, 0x03, 0x06, 0, 2, 0x03, 0x00, 0, 0,
    // Output Terminal (9 B): ID 2, USB Streaming (0x0101), source ID 1
    9, 0x24, 0x03, 2, 0x01, 0x01, 0, 1, 0,
    // Interface 3 Alt 0: Audio Streaming zero-bandwidth (9 B)
    9, 0x04, 3, 0, 0, 0x01, 0x02, 0x00, 0,
    // Interface 3 Alt 1: Audio Streaming active (9 B)
    9, 0x04, 3, 1, 1, 0x01, 0x02, 0x00, 0,
    // Class-Specific AS Interface (7 B): bTerminalLink=2, bDelay=1, PCM (0x0001)
    7, 0x24, 0x01, 2, 1, 0x01, 0x00,
    // Class-Specific AS Format Type I (11 B): 2 ch, 2 B/subframe, 16-bit, 32000 Hz (0x007D00)
    11, 0x24, 0x02, 0x01, 2, 2, 16, 1, 0x00, 0x7D, 0x00,
    // Standard AS Isochronous IN Endpoint (9 B — UAC 1.0 requires 9 bytes)
    9, 0x05, EP_AUDIO_IN, 0x05, AUDIO_MPS as u8, (AUDIO_MPS >> 8) as u8, 1, 0, 0,
    // Class-Specific AS Isochronous Endpoint (7 B): sampling freq control bit 0
    7, 0x25, 0x01, 0x00, 0x00, 0x00, 0x00,
];

const _: () = assert!(CONFIG_DESC.len() == 174);

fn encode_string_desc(index: u8, out: &mut [u8; 64]) -> Option<usize> {
    if index == 0 {
        out[..4].copy_from_slice(&[4, 0x03, 0x09, 0x04]); // en-US
        return Some(4);
    }
    let s = match index {
        1 => "haruka_apps",
        2 => "X68000 ESP32-S3",
        3 => "X68K0001",
        4 => "X68000 Audio",
        _ => return None,
    };
    let len = 2 + s.len() * 2;
    if len > out.len() {
        return None;
    }
    out[0] = len as u8;
    out[1] = 0x03;
    for (i, b) in s.bytes().enumerate() {
        out[2 + i * 2] = b;
        out[3 + i * 2] = 0;
    }
    Some(len)
}

// ---------------------------------------------------------------------------
// No-op waker for lightweight non-blocking polling on Core 1

fn noop_raw_waker() -> RawWaker {
    fn clone(_: *const ()) -> RawWaker {
        noop_raw_waker()
    }
    fn noop(_: *const ()) {}
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
    RawWaker::new(core::ptr::null(), &VTABLE)
}

fn noop_waker() -> Waker {
    unsafe { Waker::from_raw(noop_raw_waker()) }
}

// ---------------------------------------------------------------------------
// Shared internal state (Core 1 only)

struct UsbState {
    configured: u8,
    audio_alt: u8,
    dtr: bool,
    line_coding: [u8; 7],
    last_iso_ok: Instant,
    /// Text of the log is out of the queue, but not yet on its way.
    text_waits: bool,
    text_sent: bool,
}

impl UsbState {
    fn new() -> Self {
        // Default 115200 8N1.
        let baud = 115_200u32.to_le_bytes();
        Self {
            configured: 0,
            audio_alt: 0,
            dtr: false,
            line_coding: [baud[0], baud[1], baud[2], baud[3], 0, 0, 8],
            last_iso_ok: Instant::now(),
            text_waits: false,
            text_sent: false,
        }
    }

    fn baud(&self) -> u32 {
        u32::from_le_bytes([
            self.line_coding[0],
            self.line_coding[1],
            self.line_coding[2],
            self.line_coding[3],
        ])
    }
}

async fn send_control_in<C: embassy_usb_driver::ControlPipe>(cp: &mut C, data: &[u8], max_len: usize) {
    let len = data.len().min(max_len);
    if len == 0 {
        cp.accept().await;
        return;
    }
    let mps = cp.max_packet_size().max(8);
    let need_zlp = len < max_len && len % mps == 0;
    let mut offset = 0usize;
    while offset < len {
        let end = (offset + mps).min(len);
        let last = end == len && !need_zlp;
        if cp.data_in(&data[offset..end], offset == 0, last).await.is_err() {
            return;
        }
        offset = end;
    }
    if need_zlp {
        let _ = cp.data_in(&[], false, true).await;
    }
}

async fn recv_control_out<C: embassy_usb_driver::ControlPipe>(cp: &mut C, dst: &mut [u8]) -> Result<usize, EndpointError> {
    if dst.is_empty() {
        return Ok(0);
    }
    let mps = cp.max_packet_size().max(8);
    let mut offset = 0usize;
    while offset < dst.len() {
        let end = (offset + mps).min(dst.len());
        let first = offset == 0;
        let last = end == dst.len();
        let n = cp.data_out(&mut dst[offset..end], first, last).await?;
        offset += n;
        if n < mps {
            break;
        }
    }
    Ok(offset)
}

async fn run_control_pipe<'d, C: embassy_usb_driver::ControlPipe>(
    mut cp: C,
    bus: Rc<RefCell<Bus<'d>>>,
    state: Rc<RefCell<UsbState>>,
    _ep_cdc_int: PhantomEp,
) {
    let _ = _ep_cdc_int;
    let mut str_buf = [0u8; 64];
    let mut out_buf = [0u8; 16];
    loop {
        let setup = cp.setup().await;
        let bm_req = setup[0];
        let b_req = setup[1];
        let w_val = u16::from_le_bytes([setup[2], setup[3]]);
        let w_idx = u16::from_le_bytes([setup[4], setup[5]]);
        let w_len = u16::from_le_bytes([setup[6], setup[7]]) as usize;
        let req_type = bm_req & 0x60;
        let recipient = bm_req & 0x1F;
        let is_in = (bm_req & 0x80) != 0;

        if req_type == 0x00 {
            // Standard device/interface/endpoint requests.
            match (recipient, is_in, b_req) {
                // GET_STATUS
                (0, true, 0x00) | (1, true, 0x00) => {
                    send_control_in(&mut cp, &[0, 0], w_len).await;
                }
                (2, true, 0x00) => {
                    let stalled = bus.borrow_mut().endpoint_is_stalled(EndpointAddress::from(w_idx as u8));
                    send_control_in(&mut cp, &[stalled as u8, 0], w_len).await;
                }
                // CLEAR_FEATURE
                (2, false, 0x01) if w_val == 0 => {
                    let ep = w_idx as u8;
                    if ep != 0 {
                        bus.borrow_mut().endpoint_set_stalled(EndpointAddress::from(ep), false);
                    }
                    cp.accept().await;
                }
                (0, false, 0x01) | (1, false, 0x01) => {
                    cp.accept().await;
                }
                // SET_FEATURE
                (2, false, 0x03) if w_val == 0 => {
                    let ep = w_idx as u8;
                    if ep != 0 {
                        bus.borrow_mut().endpoint_set_stalled(EndpointAddress::from(ep), true);
                    }
                    cp.accept().await;
                }
                // SET_ADDRESS
                (0, false, 0x05) => {
                    cp.accept_set_address((w_val & 0x7F) as u8).await;
                }
                // GET_DESCRIPTOR
                (0, true, 0x06) => {
                    let desc_type = (w_val >> 8) as u8;
                    let desc_idx = (w_val & 0xFF) as u8;
                    match desc_type {
                        0x01 => send_control_in(&mut cp, &DEVICE_DESC, w_len).await,
                        0x02 => send_control_in(&mut cp, &CONFIG_DESC, w_len).await,
                        0x03 => {
                            if let Some(n) = encode_string_desc(desc_idx, &mut str_buf) {
                                send_control_in(&mut cp, &str_buf[..n], w_len).await;
                            } else {
                                cp.reject().await;
                            }
                        }
                        _ => cp.reject().await,
                    }
                }
                // GET_CONFIGURATION
                (0, true, 0x08) => {
                    let cfg = state.borrow().configured;
                    send_control_in(&mut cp, &[cfg], w_len).await;
                }
                // SET_CONFIGURATION
                (0, false, 0x09) => {
                    let cfg = (w_val & 0xFF) as u8;
                    if cfg <= 1 {
                        let on = cfg == 1;
                        {
                            let mut b = bus.borrow_mut();
                            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_INT), on);
                            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_OUT), on);
                            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_IN), on);
                            b.endpoint_set_enabled(EndpointAddress::from(EP_AUDIO_IN), false);
                        }
                        {
                            let mut st = state.borrow_mut();
                            st.configured = cfg;
                            st.audio_alt = 0;
                            if !on {
                                st.dtr = false;
                            }
                        }
                        USB_AUDIO_STREAMING.store(false, Ordering::Release);
                        cp.accept().await;
                    } else {
                        cp.reject().await;
                    }
                }
                // GET_INTERFACE
                (1, true, 0x0A) => {
                    let alt = if w_idx == 3 { state.borrow().audio_alt } else { 0 };
                    send_control_in(&mut cp, &[alt], w_len).await;
                }
                // SET_INTERFACE
                (1, false, 0x0B) => {
                    if w_idx == 3 && w_val <= 1 {
                        let alt = w_val as u8;
                        let stream = alt == 1;
                        {
                            let mut st = state.borrow_mut();
                            st.audio_alt = alt;
                            if stream {
                                st.last_iso_ok = Instant::now();
                            }
                        }
                        USB_AUDIO_STREAMING.store(stream, Ordering::Release);
                        bus.borrow_mut().endpoint_set_enabled(EndpointAddress::from(EP_AUDIO_IN), stream);
                        cp.accept().await;
                    } else if w_idx < 3 && w_val == 0 {
                        cp.accept().await;
                    } else {
                        cp.reject().await;
                    }
                }
                _ => cp.reject().await,
            }
        } else if req_type == 0x20 {
            // Class requests: CDC-ACM (interface 0) and UAC 1.0 sampling freq probe (EP 0x83).
            match (recipient, is_in, b_req) {
                // CDC SET_LINE_CODING
                (1, false, 0x20) if w_len <= out_buf.len() => {
                    if let Ok(n) = recv_control_out(&mut cp, &mut out_buf[..w_len]).await {
                        if n >= 7 {
                            state.borrow_mut().line_coding.copy_from_slice(&out_buf[..7]);
                        }
                        cp.accept().await;
                    }
                }
                // CDC GET_LINE_CODING
                (1, true, 0x21) => {
                    let lc = state.borrow().line_coding;
                    send_control_in(&mut cp, &lc, w_len).await;
                }
                // CDC SET_CONTROL_LINE_STATE
                (1, false, 0x22) => {
                    let new_dtr = (w_val & 1) != 0;
                    let trigger_boot = {
                        let mut st = state.borrow_mut();
                        let prev = st.dtr;
                        st.dtr = new_dtr;
                        prev && !new_dtr && st.baud() == 1200
                    };
                    if trigger_boot {
                        USB_BOOTLOADER_REQ.store(true, Ordering::Release);
                    }
                    cp.accept().await;
                }
                // CDC SEND_BREAK
                (1, false, 0x23) => {
                    cp.accept().await;
                }
                // UAC 1.0 GET_CUR sampling frequency on EP 0x83
                (2, true, 0x81) if w_idx == EP_AUDIO_IN as u16 && (w_val >> 8) == 0x01 => {
                    let f = SAMPLE_RATE.to_le_bytes();
                    send_control_in(&mut cp, &f[..3], w_len).await;
                }
                // UAC 1.0 SET_CUR sampling frequency on EP 0x83 (fixed 32 kHz)
                (2, false, 0x01) if w_idx == EP_AUDIO_IN as u16 && (w_val >> 8) == 0x01 && w_len <= 4 => {
                    if recv_control_out(&mut cp, &mut out_buf[..w_len]).await.is_ok() {
                        cp.accept().await;
                    }
                }
                _ => cp.reject().await,
            }
        } else {
            cp.reject().await;
        }
    }
}

/// Fast way out for large data on the serial port's IN endpoint.
///
/// The driver sends one packet of 64 bytes at a time, and the next one only
/// when it is polled again: about 100 KB/s while the panel is being drawn.
/// Here a whole chunk is announced to the hardware at once and its data
/// follow as the FIFO has room, which is made larger for that. The driver
/// waits while such a transfer is running, and the other way round.
mod bulk {
    use super::EP_CDC_IN;
    use x68k_frontend::capture::Chunks;

    const OTG: usize = 0x6008_0000;
    const N: usize = (EP_CDC_IN & 0x0F) as usize;
    const GRSTCTL: usize = OTG + 0x010;
    const GINTSTS: usize = OTG + 0x014;
    const GHWCFG3: usize = OTG + 0x04C;
    const GDFIFOCFG: usize = OTG + 0x05C;
    const DIEPTXF1: usize = OTG + 0x104;
    const DIEPCTL: usize = OTG + 0x900 + 0x20 * N;
    const DIEPINT: usize = OTG + 0x908 + 0x20 * N;
    const DIEPTSIZ: usize = OTG + 0x910 + 0x20 * N;
    const DTXFSTS: usize = OTG + 0x918 + 0x20 * N;
    const DOEPCTL: usize = OTG + 0xB00 + 0x20 * N;
    const DOEPTSIZ: usize = OTG + 0xB10 + 0x20 * N;
    const FIFO: usize = OTG + 0x1000 * (N + 1);
    const EPENA: u32 = 1 << 31;
    const EPDIS: u32 = 1 << 30;
    const SNAK: u32 = 1 << 27;
    const CNAK: u32 = 1 << 26;
    const INEPNE: u32 = 1 << 6;
    const EPDISD: u32 = 1 << 1;
    const TXFFLSH: u32 = 1 << 5;
    const NAKSTS: u32 = 1 << 17;
    const USBAEP: u32 = 1 << 15;
    const FIFO_WORDS: u32 = 200;
    const PACKET: usize = 64;

    fn get(a: usize) -> u32 {
        unsafe { (a as *const u32).read_volatile() }
    }
    fn set(a: usize, v: u32) {
        unsafe { (a as *mut u32).write_volatile(v) }
    }

    /// Right after a bus reset (nothing is in the FIFOs): give the endpoint's
    /// FIFO the memory that the driver leaves unused, by moving the FIFO behind
    /// it (EP3, sound) to the end.
    ///
    /// The end is not the end of the memory (256 words): the controller says
    /// in GHWCFG3 that 200 words are for the FIFOs, and in GDFIFOCFG that its
    /// own data begins there.
    pub fn enlarge_fifo() {
        let own = get(DIEPTXF1 + 4 * (N - 1));
        let next = get(DIEPTXF1 + 4 * N);
        let (start, depth) = (own & 0xFFFF, own >> 16);
        let (next_start, next_depth) = (next & 0xFFFF, next >> 16);
        let limit = match get(GDFIFOCFG) >> 16 {
            0 => FIFO_WORDS,
            info => info.min(FIFO_WORDS),
        };
        if start + depth == next_start && next_start + next_depth < limit {
            let moved = limit - next_depth;
            set(DIEPTXF1 + 4 * N, next_depth << 16 | moved);
            set(DIEPTXF1 + 4 * (N - 1), (moved - start) << 16 | start);
            // The pointers move to the new places with a flush (0x10: all).
            set(GRSTCTL, 0x10 << 6 | TXFFLSH);
            while get(GRSTCTL) & TXFFLSH != 0 {}
        }
    }

    /// What to know when the port stops working: how the FIFOs are laid out,
    /// and the registers of the endpoint, both ways.
    pub fn state() -> [u32; 8] {
        [
            get(GHWCFG3) >> 16,
            get(GDFIFOCFG) >> 16,
            get(DIEPTXF1 + 4 * (N - 1)),
            get(DIEPCTL),
            get(DIEPTSIZ),
            get(DOEPCTL),
            get(DOEPTSIZ),
            get(GINTSTS),
        ]
    }

    const ONE_PACKET: u32 = 1 << 19 | PACKET as u32;

    /// The endpoint for what the computer sends has to wait for one packet
    /// whenever the driver has fetched the one before. Is it not doing so?
    ///
    /// On the board this is so after every packet: the driver does not set
    /// EPENA again. (Packets seem to arrive nevertheless.)
    pub fn out_is_shut() -> bool {
        let ctl = get(DOEPCTL);
        ctl & USBAEP != 0 && (ctl & (EPENA | NAKSTS) != EPENA || get(DOEPTSIZ) & 0x1FFF_FFFF != ONE_PACKET)
    }

    /// Make it wait again.
    pub fn open_out() {
        esp_hal::xtensa_lx::interrupt::free(|| {
            set(DOEPTSIZ, ONE_PACKET);
            set(DOEPCTL, get(DOEPCTL) | CNAK | EPENA);
        });
    }

    /// Is something announced that the computer has not fetched completely?
    pub fn in_transfer() -> bool {
        get(DIEPCTL) & EPENA != 0
    }

    /// Bytes of the announced chunk that are not in the FIFO yet.
    #[derive(Default)]
    pub struct Sender {
        left: usize,
    }

    impl Sender {
        pub fn reset(&mut self) {
            self.left = 0;
        }

        /// In the middle of a chunk?
        pub fn busy(&self) -> bool {
            self.left > 0
        }

        /// Give up a transfer that the computer does not fetch.
        pub fn abort(&mut self) {
            let wait = |a: usize, bit: u32| (0..10_000).any(|_| get(a) & bit != 0);
            set(DIEPCTL, get(DIEPCTL) | SNAK);
            wait(DIEPINT, INEPNE);
            if get(DIEPCTL) & EPENA != 0 {
                set(DIEPCTL, get(DIEPCTL) | SNAK | EPDIS);
                wait(DIEPINT, EPDISD);
                set(DIEPINT, EPDISD);
            }
            set(GRSTCTL, (N as u32) << 6 | TXFFLSH);
            (0..10_000).any(|_| get(GRSTCTL) & TXFFLSH == 0);
            self.left = 0;
        }

        /// Hand over as much as possible without waiting. Returns the number
        /// of bytes.
        pub fn pump(&mut self, from: &mut dyn Chunks) -> usize {
            if self.left == 0 {
                if in_transfer() {
                    return 0;
                }
                let len = from.start();
                if len == 0 {
                    return 0;
                }
                set(DIEPTSIZ, (len.div_ceil(PACKET) as u32) << 19 | len as u32);
                set(DIEPCTL, get(DIEPCTL) | CNAK | EPENA);
                self.left = len;
            }
            let mut sent = 0;
            let mut room = (get(DTXFSTS) & 0xFFFF) as usize;
            while self.left > 0 {
                let n = self.left.min(PACKET);
                let words = n.div_ceil(4);
                if words > room {
                    break;
                }
                let mut packet = [0u32; PACKET / 4];
                let bytes = unsafe { core::slice::from_raw_parts_mut(packet.as_mut_ptr() as *mut u8, n) };
                from.take(bytes);
                // The interrupt handler reads the receive FIFO; that must not
                // happen in between.
                esp_hal::xtensa_lx::interrupt::free(|| packet[..words].iter().for_each(|&w| set(FIFO, w)));
                room -= words;
                self.left -= n;
                sent += n;
            }
            sent
        }
    }
}

/// The driver's interrupt handler (embassy-usb-synopsys-otg 0.4.0) looks at
/// the flag "end of the periodic part of the frame" at every interrupt but
/// never clears it. Once it is set, each interrupt that comes while a packet
/// of sound waits takes that packet back, and waits without a limit for the
/// controller to confirm this. Should the computer fetch the packet in that
/// very moment, the confirmation never comes and the core hangs. A packet
/// that missed its frame goes out two frames later anyway, so: clear the flag
/// before the driver sees it.
mod guard {
    use core::sync::atomic::{AtomicUsize, Ordering};
    use esp_hal::interrupt::{bind_handler, Priority};
    use esp_hal::peripherals::Interrupt;

    const GINTSTS: *mut u32 = 0x6008_0014 as *mut u32;
    const EOPF: u32 = 1 << 15;
    static DRIVER: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" {
        /// The table of handlers, in RAM (one address each).
        static __INTERRUPTS: [usize; 1];
    }

    #[esp_hal::handler(priority = Priority::max())]
    fn usb_interrupt() {
        // Writing 1 clears a flag, 0 leaves the others alone.
        unsafe { GINTSTS.write_volatile(EOPF) };
        let driver = DRIVER.load(Ordering::Relaxed);
        if driver != 0 {
            unsafe { core::mem::transmute::<usize, extern "C" fn()>(driver)() }
        }
    }

    /// Put `usb_interrupt` in front of the driver's handler, which has to be
    /// bound already, on this core.
    pub fn install() {
        // `esp_hal::interrupt::bound_handler` is no help: the compiler takes
        // the table for constant, and it returns the default handler (which
        // panics) whatever has been bound.
        let entry = unsafe { (&raw const __INTERRUPTS as *const usize).add(Interrupt::USB as usize) };
        DRIVER.store(unsafe { entry.read_volatile() }, Ordering::Relaxed);
        bind_handler(Interrupt::USB, usb_interrupt);
    }
}

/// See `bulk::state`.
pub fn port_state() -> [u32; 8] {
    bulk::state()
}

struct PhantomEp;

async fn run_cdc_out<E: embassy_usb_driver::EndpointOut>(mut ep: E) {
    let mut buf = [0u8; 64];
    loop {
        ep.wait_enabled().await;
        while let Ok(n) = ep.read(&mut buf).await {
            USB_OUT_PACKETS.fetch_add(1, Ordering::Relaxed);
            if n > 0 {
                cdc_rx_push(&buf[..n]);
            }
        }
    }
}

async fn run_cdc_in<E: embassy_usb_driver::EndpointIn>(mut ep: E, state: Rc<RefCell<UsbState>>) {
    let mut buf = [0u8; 64];
    loop {
        ep.wait_enabled().await;
        loop {
            let ready = {
                let st = state.borrow();
                st.configured != 0 && st.dtr
            };
            if !ready {
                // Yield until host configures and opens the serial port.
                core::future::poll_fn(|_| {
                    let st = state.borrow();
                    if st.configured != 0 && st.dtr {
                        Poll::Ready(())
                    } else {
                        Poll::Pending
                    }
                })
                .await;
            }
            let n = cdc_tx_pop(&mut buf);
            if n == 0 {
                core::future::poll_fn(|_| {
                    let st = state.borrow();
                    if st.configured == 0 || !st.dtr || !cdc_tx_is_empty() {
                        Poll::Ready(())
                    } else {
                        Poll::Pending
                    }
                })
                .await;
                continue;
            }
            state.borrow_mut().text_waits = true;
            let sent = ep.write(&buf[..n]).await;
            {
                let mut st = state.borrow_mut();
                (st.text_waits, st.text_sent) = (false, true);
            }
            if sent.is_err() {
                // Re-queue dropped chunk? Better to drop cleanly on disconnect.
                break;
            }
            if n == 64 && cdc_tx_is_empty() && ep.write(&[]).await.is_err() {
                break;
            }
        }
    }
}

async fn run_audio_iso_in<E: embassy_usb_driver::EndpointIn>(
    mut ep: E,
    state: Rc<RefCell<UsbState>>,
    pcm: Rc<RefCell<PcmRing>>,
) {
    let mut pkt = [0u8; AUDIO_MPS as usize];
    let mut tone_phase: usize = 0;
    loop {
        ep.wait_enabled().await;
        while USB_AUDIO_STREAMING.load(Ordering::Acquire) {
            if USB_TEST_TONE.load(Ordering::Relaxed) {
                for i in 0..32 {
                    let s = SINE64[tone_phase & 63].to_le_bytes();
                    let o = i * 4;
                    pkt[o] = s[0];
                    pkt[o + 1] = s[1];
                    pkt[o + 2] = s[0];
                    pkt[o + 3] = s[1];
                    tone_phase = (tone_phase + 1) & 63;
                }
            } else {
                let got = pcm.borrow_mut().pop_le_bytes(32, &mut pkt);
                if got < 32 {
                    USB_ISO_UNDERRUNS.fetch_add(1, Ordering::Relaxed);
                }
            }
            match ep.write(&pkt[..128]).await {
                Ok(()) => {
                    USB_ISO_PACKETS.fetch_add(1, Ordering::Relaxed);
                    state.borrow_mut().last_iso_ok = Instant::now();
                }
                Err(EndpointError::Disabled) => break,
                Err(_) => break,
            }
        }
    }
}

/// Non-blocking composite USB device polled from Core 1.
pub struct UsbComposite {
    bus: Rc<RefCell<Bus<'static>>>,
    state: Rc<RefCell<UsbState>>,
    pcm: Rc<RefCell<PcmRing>>,
    ctrl_fut: Pin<Box<dyn Future<Output = ()>>>,
    cdc_out_fut: Pin<Box<dyn Future<Output = ()>>>,
    cdc_in_fut: Pin<Box<dyn Future<Output = ()>>>,
    iso_in_fut: Pin<Box<dyn Future<Output = ()>>>,
    _ep_cdc_int_keep: Cell<u8>,
    bulk: bulk::Sender,
    /// The last transfer was a chunk: the log may go next.
    text_turn: bool,
    /// A bus reset may have cut a chunk off.
    cut_off: bool,
    /// When the chunk being sent last got on.
    progress: Instant,
    /// Chunks given up because the computer did not fetch them.
    pub stuck: u16,
    /// Since when the endpoint for data from the computer does not wait for
    /// any.
    out_shut: Option<Instant>,
    guarded: bool,
    /// Cycle counter at the last `poll`.
    last_poll: u32,
}

impl UsbComposite {
    pub fn new(usb: Usb<'static>) -> Self {
        let mut drv = Driver::new(usb, ep_out_buf(), Config::default());

        let ep_cdc_int = drv
            .alloc_endpoint_in(EndpointType::Interrupt, Some(EndpointAddress::from(EP_CDC_INT)), 8, 255)
            .expect("alloc EP1 IN");
        let _ = ep_cdc_int;
        let ep_cdc_out = drv
            .alloc_endpoint_out(EndpointType::Bulk, Some(EndpointAddress::from(EP_CDC_OUT)), 64, 0)
            .expect("alloc EP2 OUT");
        let ep_cdc_in = drv
            .alloc_endpoint_in(EndpointType::Bulk, Some(EndpointAddress::from(EP_CDC_IN)), 64, 0)
            .expect("alloc EP2 IN");
        let ep_audio_in = drv
            .alloc_endpoint_in(EndpointType::Isochronous, Some(EndpointAddress::from(EP_AUDIO_IN)), AUDIO_MPS, 1)
            .expect("alloc EP3 ISO IN");

        let (bus, cp) = drv.start(64);
        let bus = Rc::new(RefCell::new(bus));
        let state = Rc::new(RefCell::new(UsbState::new()));
        let pcm = Rc::new(RefCell::new(PcmRing::new()));

        Self {
            bus: bus.clone(),
            state: state.clone(),
            pcm: pcm.clone(),
            ctrl_fut: Box::pin(run_control_pipe(cp, bus, state.clone(), PhantomEp)),
            cdc_out_fut: Box::pin(run_cdc_out(ep_cdc_out)),
            cdc_in_fut: Box::pin(run_cdc_in(ep_cdc_in, state.clone())),
            iso_in_fut: Box::pin(run_audio_iso_in(ep_audio_in, state, pcm)),
            _ep_cdc_int_keep: Cell::new(0),
            bulk: bulk::Sender::default(),
            text_turn: false,
            cut_off: false,
            progress: Instant::now(),
            stuck: 0,
            out_shut: None,
            guarded: false,
            last_poll: esp_hal::xtensa_lx::timer::get_cycle_count(),
        }
    }

    /// Was a chunk cut off since the last call (bus reset, or given up)? What
    /// was being sent has to be thrown away then.
    pub fn take_cut_off(&mut self) -> bool {
        core::mem::take(&mut self.cut_off)
    }

    /// Has a program on the computer opened the serial port?
    pub fn port_open(&self) -> bool {
        let st = self.state.borrow();
        st.configured != 0 && st.dtr
    }

    /// Is a chunk partly sent? Then `send_chunks` needs the same source.
    pub fn in_chunk(&self) -> bool {
        self.bulk.busy()
    }

    /// Send chunks on the serial port, between the text of the log, as far as
    /// that is possible without waiting. Returns the number of bytes.
    pub fn send_chunks(&mut self, from: &mut dyn Chunks) -> usize {
        if !self.port_open() {
            return 0;
        }
        let text = self.text_turn && (self.state.borrow().text_waits || !cdc_tx_is_empty());
        let n = if text && !self.bulk.busy() { 0 } else { self.bulk.pump(from) };
        self.text_turn |= n > 0;
        if n > 0 || !(self.bulk.busy() || bulk::in_transfer()) {
            self.progress = Instant::now();
        } else if self.progress.elapsed() > Duration::from_millis(1500) {
            self.bulk.abort();
            self.cut_off = true;
            self.stuck = self.stuck.wrapping_add(1);
        }
        n
    }

    pub fn pcm_len_frames(&self) -> usize {
        self.pcm.borrow().len_frames()
    }

    pub fn pcm_free_frames(&self) -> usize {
        self.pcm.borrow().free_frames()
    }

    pub fn skip_pcm(&self, frames: usize) {
        self.pcm.borrow_mut().skip(frames);
    }

    pub fn push_pcm(&self, samples: &[i16]) {
        self.pcm.borrow_mut().push_interleaved(samples);
    }

    pub fn clear_pcm(&self) {
        self.pcm.borrow_mut().clear();
    }

    /// Open the endpoint again if it stays shut for more than a moment.
    fn watch_out(&mut self) {
        if !bulk::out_is_shut() {
            self.out_shut = None;
        } else if self.out_shut.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(20) {
            self.out_shut = None;
            bulk::open_out();
            USB_OUT_REPAIRS.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Perform one non-blocking poll of the bus, control pipe, CDC, and UAC1 ISO IN.
    pub fn poll(&mut self) {
        let now = esp_hal::xtensa_lx::timer::get_cycle_count();
        let gap = now.wrapping_sub(self.last_poll);
        self.last_poll = now;
        if gap > LONG_GAP {
            USB_LONG_GAPS.fetch_add(1, Ordering::Relaxed);
        }
        USB_LONGEST_GAP.fetch_max(gap, Ordering::Relaxed);
        let waker = noop_waker();
        let mut cx = Context::from_waker(&waker);

        // Poll bus events (initializes hardware on first call).
        let ev = {
            let mut b = self.bus.borrow_mut();
            let mut f = pin!(b.poll());
            match f.as_mut().poll(&mut cx) {
                Poll::Ready(e) => Some(e),
                Poll::Pending => None,
            }
        };
        if !self.guarded {
            // The first call has bound the driver's interrupt handler.
            self.guarded = true;
            guard::install();
        }
        if let Some(Event::Reset) = ev {
            {
                let mut st = self.state.borrow_mut();
                st.configured = 0;
                st.audio_alt = 0;
                st.dtr = false;
            }
            USB_AUDIO_STREAMING.store(false, Ordering::Release);
            self.bulk.reset();
            self.cut_off = true;
            bulk::enlarge_fifo();
            let mut b = self.bus.borrow_mut();
            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_INT), false);
            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_OUT), false);
            b.endpoint_set_enabled(EndpointAddress::from(EP_CDC_IN), false);
            b.endpoint_set_enabled(EndpointAddress::from(EP_AUDIO_IN), false);
            self.pcm.borrow_mut().clear();
        }

        // Poll control, CDC, and audio futures.
        let _ = self.ctrl_fut.as_mut().poll(&mut cx);
        let _ = self.cdc_out_fut.as_mut().poll(&mut cx);
        self.watch_out();
        let _ = self.cdc_in_fut.as_mut().poll(&mut cx);
        if core::mem::take(&mut self.state.borrow_mut().text_sent) {
            self.text_turn = false;
        }
        let _ = self.iso_in_fut.as_mut().poll(&mut cx);

        // ISO IN self-healing watchdog: if streaming stalls for > 20 ms
        // (e.g. host paused or even/odd parity desync), re-enable EP3 IN.
        if USB_AUDIO_STREAMING.load(Ordering::Acquire) {
            let stalled = self.state.borrow().last_iso_ok.elapsed() > Duration::from_millis(20);
            if stalled {
                USB_ISO_RESETS.fetch_add(1, Ordering::Relaxed);
                {
                    let mut b = self.bus.borrow_mut();
                    b.endpoint_set_enabled(EndpointAddress::from(EP_AUDIO_IN), false);
                    b.endpoint_set_enabled(EndpointAddress::from(EP_AUDIO_IN), true);
                }
                self.state.borrow_mut().last_iso_ok = Instant::now();
            }
        }
    }
}

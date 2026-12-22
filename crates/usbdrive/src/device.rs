//! The USB device around `msc`: descriptors, control requests, and the
//! bookkeeping that keeps the bulk endpoints in step with the computer.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Written for a driver that implements `embassy-usb-driver`, polled in a
//! loop without interrupts waking anything.

use crate::msc::{self, Control, Drive, PACKET};
use alloc::boxed::Box;
use alloc::rc::Rc;
use core::cell::{Cell, RefCell};
use core::future::{poll_fn, Future};
use core::pin::{pin, Pin};
use core::task::{Context, Poll, Waker};
use embassy_usb_driver::{Bus, ControlPipe, Driver, EndpointAddress, EndpointType, Event};

const EP_OUT: u8 = 0x01;
const EP_IN: u8 = 0x81;

/// Espressif's vendor ID with a product ID of its own, so that a computer
/// does not take the drive for the serial/audio device (0x4002). Neither is
/// officially assigned.
const DEVICE: [u8; 18] = [
    18, 0x01, 0x00, 0x02, // USB 2.00
    0, 0, 0, 64, // class: see the interface
    0x3A, 0x30, 0x0F, 0x40, // 303A:400F
    0x00, 0x01, 1, 2, 3, 1,
];

const CONFIGURATION: [u8; 32] = [
    9,
    0x02,
    32,
    0,
    1,
    1,
    0,
    0x80,
    250, // bus powered, 500 mA
    9,
    0x04,
    0,
    0,
    2,
    0x08,
    0x06,
    0x50,
    0, // mass storage, SCSI, Bulk-Only
    7,
    0x05,
    EP_OUT,
    0x02,
    PACKET as u8,
    0,
    0, //
    7,
    0x05,
    EP_IN,
    0x02,
    PACKET as u8,
    0,
    0,
];

/// 12 digits, only 0-9 and A-F: a rule of Bulk-Only Transport.
const STRINGS: [&str; 3] = ["haruka_apps", "X68000 DRIVE", "000068000001"];

/// State shared by the control requests and the bulk endpoints.
#[derive(Default)]
struct Link {
    configured: Cell<bool>,
    control: Control,
    /// Drop the conversation on the bulk endpoints and, if true, start a new
    /// one.
    restart: Cell<Option<bool>>,
}

impl Link {
    /// Start over on the bulk endpoints; returns when that has happened.
    async fn restart(&self, open: bool) {
        self.restart.set(Some(open));
        poll_fn(|_| if self.restart.get().is_some() { Poll::Pending } else { Poll::Ready(()) }).await
    }
}

async fn answer<C: ControlPipe>(cp: &mut C, data: &[u8], asked: usize) {
    let len = data.len().min(asked);
    if len == 0 {
        return cp.accept().await;
    }
    let mps = cp.max_packet_size();
    // Fewer bytes than asked for must end with a short packet.
    let extra = len < asked && len % mps == 0;
    let count = len.div_ceil(mps);
    for (i, p) in data[..len].chunks(mps).enumerate() {
        if cp.data_in(p, i == 0, i + 1 == count && !extra).await.is_err() {
            return;
        }
    }
    if extra {
        let _ = cp.data_in(&[], false, true).await;
    }
}

fn string(index: u8, out: &mut [u8; 64]) -> Option<usize> {
    if index == 0 {
        out[..4].copy_from_slice(&[4, 0x03, 0x09, 0x04]);
        return Some(4);
    }
    let s = STRINGS.get(index as usize - 1)?;
    let len = 2 + 2 * s.len();
    out[0] = len as u8;
    out[1] = 0x03;
    for (o, b) in out[2..].chunks_mut(2).zip(s.bytes()) {
        o.copy_from_slice(&[b, 0]);
    }
    Some(len)
}

async fn control_requests<C: ControlPipe, B: Bus>(
    mut cp: C,
    bus: Rc<RefCell<B>>,
    link: Rc<Link>,
    reset_toggle: fn(u8),
) {
    let mut text = [0u8; 64];
    loop {
        let s = cp.setup().await;
        let value = u16::from_le_bytes([s[2], s[3]]);
        let index = u16::from_le_bytes([s[4], s[5]]);
        let asked = u16::from_le_bytes([s[6], s[7]]) as usize;
        let ep = index as u8;
        let bulk = ep == EP_OUT || ep == EP_IN;
        match (s[0], s[1]) {
            // GET_STATUS
            (0x80 | 0x81, 0x00) => answer(&mut cp, &[0, 0], asked).await,
            (0x82, 0x00) => {
                let stalled = bulk && bus.borrow_mut().endpoint_is_stalled(EndpointAddress::from(ep));
                answer(&mut cp, &[stalled as u8, 0], asked).await;
            }
            // CLEAR_FEATURE, SET_FEATURE: endpoint halt
            (0x02, 0x01) if value == 0 => {
                // After a broken command block, only a reset helps.
                if bulk && !link.control.broken.get() {
                    bus.borrow_mut().endpoint_set_stalled(EndpointAddress::from(ep), false);
                    reset_toggle(ep);
                }
                cp.accept().await;
            }
            (0x02, 0x03) if value == 0 => {
                if bulk {
                    bus.borrow_mut().endpoint_set_stalled(EndpointAddress::from(ep), true);
                }
                cp.accept().await;
            }
            (0x00 | 0x01, 0x01) => cp.accept().await,
            (0x00, 0x05) => cp.accept_set_address(value as u8 & 0x7F).await,
            // GET_DESCRIPTOR
            (0x80, 0x06) => match value >> 8 {
                1 => answer(&mut cp, &DEVICE, asked).await,
                2 => answer(&mut cp, &CONFIGURATION, asked).await,
                3 => match string(value as u8, &mut text) {
                    Some(n) => answer(&mut cp, &text[..n], asked).await,
                    None => cp.reject().await,
                },
                _ => cp.reject().await,
            },
            // GET/SET_CONFIGURATION, GET/SET_INTERFACE
            (0x80, 0x08) => answer(&mut cp, &[link.configured.get() as u8], asked).await,
            (0x00, 0x09) if value <= 1 => {
                link.configured.set(value == 1);
                link.restart(value == 1).await;
                cp.accept().await;
            }
            (0x81, 0x0A) if index == 0 => answer(&mut cp, &[0], asked).await,
            (0x01, 0x0B) if index == 0 && value == 0 => {
                link.restart(link.configured.get()).await;
                cp.accept().await;
            }
            // Bulk-Only Mass Storage Reset, Get Max LUN
            (0x21, 0xFF) if index == 0 => {
                link.restart(link.configured.get()).await;
                cp.accept().await;
            }
            (0xA1, 0xFE) if index == 0 => answer(&mut cp, &[0], asked).await,
            _ => cp.reject().await,
        }
    }
}

pub struct UsbDrive<B: Bus> {
    bus: Rc<RefCell<B>>,
    link: Rc<Link>,
    control: Pin<Box<dyn Future<Output = ()>>>,
    bulk: Pin<Box<dyn Future<Output = ()>>>,
    reset_toggle: fn(u8),
    /// The endpoints are open (since the first SET_CONFIGURATION after a bus
    /// reset).
    open: bool,
    /// The endpoints are stalled because of a broken command block.
    stalled: bool,
}

impl<B: Bus + 'static> UsbDrive<B> {
    /// `reset_toggle`: make the next packet of an endpoint DATA0 (the driver
    /// trait has no call for it).
    pub fn new<V: Driver<'static, Bus = B>, D: Drive + 'static>(
        mut driver: V,
        drive: Rc<RefCell<D>>,
        reset_toggle: fn(u8),
    ) -> Self {
        let out = driver
            .alloc_endpoint_out(EndpointType::Bulk, Some(EndpointAddress::from(EP_OUT)), PACKET as u16, 0)
            .expect("bulk OUT");
        let inp = driver
            .alloc_endpoint_in(EndpointType::Bulk, Some(EndpointAddress::from(EP_IN)), PACKET as u16, 0)
            .expect("bulk IN");
        let (bus, cp) = driver.start(64);
        let bus = Rc::new(RefCell::new(bus));
        let link = Rc::new(Link::default());
        let l = link.clone();
        UsbDrive {
            control: Box::pin(control_requests(cp, bus.clone(), link.clone(), reset_toggle)),
            bulk: Box::pin(async move {
                let mut buf = Box::new([0u8; msc::BUFFER]);
                msc::run(out, inp, &drive, &l.control, &mut buf).await;
            }),
            bus,
            link,
            reset_toggle,
            open: false,
            stalled: false,
        }
    }

    /// The computer has set up the drive.
    pub fn configured(&self) -> bool {
        self.link.configured.get()
    }

    /// Drop the conversation on the bulk endpoints, and get them ready for a
    /// new one if `open`.
    fn restart(&mut self, open: bool, cx: &mut Context<'_>) {
        self.link.control.broken.set(false);
        self.link.control.abort.set(true);
        let _ = self.bulk.as_mut().poll(cx);
        self.link.control.abort.set(false);
        self.stalled = false;
        if !open {
            return;
        }
        {
            let mut bus = self.bus.borrow_mut();
            let (out, inp) = (EndpointAddress::from(EP_OUT), EndpointAddress::from(EP_IN));
            if self.open {
                // Throws away a packet that waits to be sent. The other
                // endpoint stays open: it may be receiving, and cannot be
                // closed reliably then.
                bus.endpoint_set_enabled(inp, false);
            } else {
                bus.endpoint_set_enabled(out, true);
            }
            bus.endpoint_set_enabled(inp, true);
            bus.endpoint_set_stalled(out, false);
            bus.endpoint_set_stalled(inp, false);
        }
        self.open = true;
        (self.reset_toggle)(EP_OUT);
        (self.reset_toggle)(EP_IN);
        // Throws away a packet that was received before.
        let _ = self.bulk.as_mut().poll(cx);
    }

    /// Do whatever is possible without waiting. Call this all the time.
    pub fn poll(&mut self) {
        let mut cx = Context::from_waker(Waker::noop());
        let event = {
            let mut bus = self.bus.borrow_mut();
            let mut f = pin!(bus.poll());
            f.as_mut().poll(&mut cx)
        };
        if event == Poll::Ready(Event::Reset) {
            self.link.configured.set(false);
            self.link.restart.set(None);
            self.restart(false, &mut cx);
            let mut bus = self.bus.borrow_mut();
            bus.endpoint_set_enabled(EndpointAddress::from(EP_OUT), false);
            bus.endpoint_set_enabled(EndpointAddress::from(EP_IN), false);
            self.open = false;
        }
        let _ = self.control.as_mut().poll(&mut cx);
        if let Some(open) = self.link.restart.get() {
            self.restart(open, &mut cx);
            self.link.restart.set(None);
            let _ = self.control.as_mut().poll(&mut cx);
        }
        let _ = self.bulk.as_mut().poll(&mut cx);
        if self.link.control.broken.get() && !self.stalled {
            self.stalled = true;
            let mut bus = self.bus.borrow_mut();
            for ep in [EP_OUT, EP_IN] {
                bus.endpoint_set_stalled(EndpointAddress::from(ep), true);
            }
        }
    }
}

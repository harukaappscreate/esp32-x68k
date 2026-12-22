//! USB mass storage class: Bulk-Only Transport with the SCSI commands that
//! computers send to a removable drive.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Written from the public specifications ("USB Mass Storage Class
//! Bulk-Only Transport" 1.0, SPC-2, SBC-2).
//!
//! Every command is answered with exactly as much data as the computer asked
//! for (padded with zeros where there is less), and the status says how much
//! of it counts. So the endpoints only need to be stalled after a broken
//! command block.

use core::cell::{Cell, RefCell};
use core::future::{poll_fn, Future};
use core::pin::pin;
use core::task::Poll;
use embassy_usb_driver::{EndpointError, EndpointIn, EndpointOut};

pub const BLOCK: usize = 512;
/// Size of the bulk packets (full speed).
pub const PACKET: usize = 64;
/// Size of the buffer given to `run`.
pub const BUFFER: usize = 4096;

/// The drive behind the USB side.
pub trait Drive {
    /// Number of `BLOCK`s.
    fn blocks(&self) -> u32;
    fn read(&mut self, block: u32, buf: &mut [u8]) -> bool;
    fn write(&mut self, block: u32, data: &[u8]) -> bool;
    /// The computer wants everything stored. Called again until it returns
    /// true.
    fn sync(&mut self) -> bool;
    /// Taken out (`true`) by the computer.
    fn eject(&mut self);
    fn ejected(&self) -> bool;
}

/// Shared with the handler of the control requests.
#[derive(Default)]
pub struct Control {
    /// A broken command block came in: both endpoints must be stalled until
    /// the reset request.
    pub broken: Cell<bool>,
    /// Drop the current command and wait until this is false again.
    pub abort: Cell<bool>,
}

impl Control {
    /// Wait for an endpoint, but not when the conversation is over.
    async fn guard<T>(&self, f: impl Future<Output = Result<T, EndpointError>>) -> Result<T, EndpointError> {
        let mut f = pin!(f);
        poll_fn(|cx| if self.abort.get() { Poll::Ready(Err(EndpointError::Disabled)) } else { f.as_mut().poll(cx) })
            .await
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Sense {
    key: u8,
    code: u8,
}
const OK: Sense = Sense { key: 0, code: 0 };
const NOT_READY: Sense = Sense { key: 2, code: 0x3A }; // medium not present
const READ_ERROR: Sense = Sense { key: 3, code: 0x11 };
const WRITE_ERROR: Sense = Sense { key: 3, code: 0x0C };
const BAD_COMMAND: Sense = Sense { key: 5, code: 0x20 };
const BAD_ADDRESS: Sense = Sense { key: 5, code: 0x21 };
const BAD_FIELD: Sense = Sense { key: 5, code: 0x24 };

/// Command block wrapper.
struct Command {
    tag: [u8; 4],
    len: usize,
    to_host: bool,
    cb: [u8; 16],
}

impl Command {
    fn parse(p: &[u8]) -> Option<Command> {
        if p.len() != 31 || &p[..4] != b"USBC" || p[12] & 0x7F != 0 || p[13] != 0 || !(1..=16).contains(&p[14]) {
            return None;
        }
        let mut cb = [0u8; 16];
        let n = p[14] as usize;
        cb[..n].copy_from_slice(&p[15..15 + n]);
        Some(Command {
            tag: [p[4], p[5], p[6], p[7]],
            len: u32::from_le_bytes([p[8], p[9], p[10], p[11]]) as usize,
            to_host: p[12] & 0x80 != 0,
            cb,
        })
    }
    fn be32(&self, o: usize) -> u32 {
        u32::from_be_bytes([self.cb[o], self.cb[o + 1], self.cb[o + 2], self.cb[o + 3]])
    }
    fn be16(&self, o: usize) -> u32 {
        u16::from_be_bytes([self.cb[o], self.cb[o + 1]]) as u32
    }
}

/// Let the caller do something else once.
async fn pause() {
    let mut first = true;
    poll_fn(|cx| {
        if core::mem::take(&mut first) {
            cx.waker().wake_by_ref();
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await
}

struct Transport<'a, O, I, D> {
    out: O,
    inp: I,
    drive: &'a RefCell<D>,
    control: &'a Control,
    buf: &'a mut [u8],
    sense: Sense,
}

/// Serve the drive on a pair of bulk endpoints, for ever.
pub async fn run<O: EndpointOut, I: EndpointIn, D: Drive>(
    out: O,
    inp: I,
    drive: &RefCell<D>,
    control: &Control,
    buf: &mut [u8; BUFFER],
) -> ! {
    let mut t = Transport { out, inp, drive, control, buf, sense: OK };
    loop {
        while control.abort.get() {
            pause().await;
        }
        t.out.wait_enabled().await;
        t.inp.wait_enabled().await;
        // A packet of the conversation before this one.
        let mut old = [0u8; PACKET];
        poll_fn(|cx| {
            let _ = pin!(t.out.read(&mut old)).poll(cx);
            Poll::Ready(())
        })
        .await;
        // Until the bus is reset or the conversation is dropped.
        while t.command().await.is_ok() {}
        pause().await;
    }
}

impl<O: EndpointOut, I: EndpointIn, D: Drive> Transport<'_, O, I, D> {
    async fn command(&mut self) -> Result<(), EndpointError> {
        let mut p = [0u8; PACKET];
        let n = self.control.guard(self.out.read(&mut p)).await?;
        let Some(c) = Command::parse(&p[..n]) else {
            self.control.broken.set(true);
            while self.control.broken.get() {
                pause().await;
            }
            return Ok(());
        };
        // Bytes that count, and what to remember for REQUEST SENSE.
        let (used, sense) = self.execute(&c).await?;
        let mut csw = [0u8; 13];
        csw[..4].copy_from_slice(b"USBS");
        csw[4..8].copy_from_slice(&c.tag);
        csw[8..12].copy_from_slice(&((c.len - used.min(c.len)) as u32).to_le_bytes());
        csw[12] = (sense != OK) as u8;
        if sense != OK {
            self.sense = sense;
        }
        self.control.guard(self.inp.write(&csw)).await
    }

    async fn execute(&mut self, c: &Command) -> Result<(usize, Sense), EndpointError> {
        let ejected = self.drive.borrow().ejected();
        let blocks = self.drive.borrow().blocks();
        let mut r = [0u8; 36];
        match c.cb[0] {
            // TEST UNIT READY
            0x00 => self.no_data(c, if ejected { NOT_READY } else { OK }).await,
            // REQUEST SENSE
            0x03 => {
                let s = core::mem::replace(&mut self.sense, OK);
                r[0] = 0x70;
                r[2] = s.key;
                r[7] = 10;
                r[12] = s.code;
                self.reply(c, &r[..18], c.cb[4] as usize).await
            }
            // INQUIRY
            0x12 if c.cb[1] & 1 != 0 => match c.cb[2] {
                0x00 => self.reply(c, &[0, 0, 0, 2, 0x00, 0x80], c.be16(3) as usize).await,
                0x80 => self.reply(c, b"\x00\x80\x00\x08X68KDRV1", c.be16(3) as usize).await,
                _ => self.no_data(c, BAD_FIELD).await,
            },
            0x12 => {
                r[1] = 0x80; // removable
                r[2] = 4; // SPC-2
                r[3] = 2;
                r[4] = 31;
                r[8..16].copy_from_slice(b"X68000  ");
                r[16..32].copy_from_slice(b"ESP32-S3 DRIVE  ");
                r[32..36].copy_from_slice(b"0.20");
                self.reply(c, &r, c.be16(3) as usize).await
            }
            // MODE SENSE (6) and (10): no pages, not write protected
            0x1A => self.reply(c, &[3, 0, 0, 0], c.cb[4] as usize).await,
            0x5A => self.reply(c, &[0, 6, 0, 0, 0, 0, 0, 0], c.be16(7) as usize).await,
            // START STOP UNIT
            0x1B => {
                if c.cb[4] & 3 == 2 {
                    self.sync().await?;
                    self.drive.borrow_mut().eject();
                }
                self.no_data(c, OK).await
            }
            // PREVENT ALLOW MEDIUM REMOVAL, VERIFY (10)
            0x1E | 0x2F => self.no_data(c, OK).await,
            // READ FORMAT CAPACITIES
            0x23 => {
                r[3] = 8;
                r[4..8].copy_from_slice(&blocks.to_be_bytes());
                r[8..12].copy_from_slice(&(BLOCK as u32).to_be_bytes());
                r[8] = if ejected { 3 } else { 2 };
                self.reply(c, &r[..12], c.be16(7) as usize).await
            }
            _ if ejected => self.no_data(c, NOT_READY).await,
            // READ CAPACITY (10)
            0x25 => {
                r[..4].copy_from_slice(&(blocks - 1).to_be_bytes());
                r[4..8].copy_from_slice(&(BLOCK as u32).to_be_bytes());
                self.reply(c, &r[..8], 8).await
            }
            // READ (10), WRITE (10)
            0x28 | 0x2A => {
                let (first, count) = (c.be32(2), c.be16(7));
                if first as u64 + count as u64 > blocks as u64 {
                    self.no_data(c, BAD_ADDRESS).await
                } else if c.cb[0] == 0x28 {
                    self.read(c, first, count as usize * BLOCK).await
                } else {
                    self.write(c, first, count as usize * BLOCK).await
                }
            }
            // SYNCHRONIZE CACHE (10)
            0x35 => {
                self.sync().await?;
                self.no_data(c, OK).await
            }
            // REPORT LUNS
            0xA0 => self.reply(c, &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], c.be32(6) as usize).await,
            _ => self.no_data(c, BAD_COMMAND).await,
        }
    }

    async fn sync(&mut self) -> Result<(), EndpointError> {
        while !self.drive.borrow_mut().sync() {
            pause().await;
            if self.control.abort.get() {
                return Err(EndpointError::Disabled);
            }
        }
        Ok(())
    }

    /// Finish a command that has no data of its own, whatever the computer
    /// expects.
    async fn no_data(&mut self, c: &Command, sense: Sense) -> Result<(usize, Sense), EndpointError> {
        if c.to_host {
            self.pad(c.len).await?;
        } else {
            self.discard(c.len).await?;
        }
        Ok((0, sense))
    }

    async fn reply(&mut self, c: &Command, data: &[u8], allowed: usize) -> Result<(usize, Sense), EndpointError> {
        if !c.to_host {
            return self.no_data(c, if c.len == 0 { OK } else { BAD_FIELD }).await;
        }
        let n = data.len().min(allowed).min(c.len);
        self.buf[..n].copy_from_slice(&data[..n]);
        // One stream of packets: the padding continues the last one.
        let total = c.len;
        let first = total.min(self.buf.len());
        self.buf[n..first].fill(0);
        self.send(first).await?;
        self.pad(total - first).await?;
        Ok((n, OK))
    }

    /// Send the first `n` bytes of the buffer.
    async fn send(&mut self, n: usize) -> Result<(), EndpointError> {
        for p in self.buf[..n].chunks(PACKET) {
            self.control.guard(self.inp.write(p)).await?;
        }
        Ok(())
    }

    /// Send `n` zeros.
    async fn pad(&mut self, mut n: usize) -> Result<(), EndpointError> {
        if n > 0 {
            self.buf.fill(0);
        }
        while n > 0 {
            let k = n.min(self.buf.len());
            self.send(k).await?;
            n -= k;
        }
        Ok(())
    }

    /// Receive `n` bytes into the buffer.
    async fn receive(&mut self, n: usize) -> Result<(), EndpointError> {
        let mut got = 0;
        while got < n {
            let k = if n - got >= PACKET {
                self.control.guard(self.out.read(&mut self.buf[got..got + PACKET])).await?
            } else {
                let mut p = [0u8; PACKET];
                let k = self.control.guard(self.out.read(&mut p)).await?.min(n - got);
                self.buf[got..got + k].copy_from_slice(&p[..k]);
                k
            };
            got += k;
            if k < PACKET && got < n {
                // Cut short by the computer; the rest does not come.
                self.buf[got..n].fill(0);
                break;
            }
        }
        Ok(())
    }

    async fn discard(&mut self, mut n: usize) -> Result<(), EndpointError> {
        while n > 0 {
            let k = n.min(self.buf.len());
            self.receive(k).await?;
            n -= k;
        }
        Ok(())
    }

    async fn read(&mut self, c: &Command, mut block: u32, bytes: usize) -> Result<(usize, Sense), EndpointError> {
        if !c.to_host {
            return self.no_data(c, if bytes == 0 { OK } else { BAD_FIELD }).await;
        }
        let bytes = bytes.min(c.len);
        let mut done = 0;
        while done < bytes {
            let k = (bytes - done).min(self.buf.len());
            let whole = k.div_ceil(BLOCK) * BLOCK;
            if !self.drive.borrow_mut().read(block, &mut self.buf[..whole]) {
                self.pad(c.len - done).await?;
                return Ok((done, READ_ERROR));
            }
            self.send(k).await?;
            block += (whole / BLOCK) as u32;
            done += k;
        }
        self.pad(c.len - done).await?;
        Ok((done, OK))
    }

    async fn write(&mut self, c: &Command, mut block: u32, bytes: usize) -> Result<(usize, Sense), EndpointError> {
        if c.to_host {
            return self.no_data(c, if bytes == 0 { OK } else { BAD_FIELD }).await;
        }
        let bytes = bytes.min(c.len / BLOCK * BLOCK);
        let mut done = 0;
        while done < bytes {
            let k = (bytes - done).min(self.buf.len());
            self.receive(k).await?;
            if !self.drive.borrow_mut().write(block, &self.buf[..k]) {
                self.discard(c.len - done - k).await?;
                return Ok((done, WRITE_ERROR));
            }
            block += (k / BLOCK) as u32;
            done += k;
        }
        self.discard(c.len - done).await?;
        Ok((done, OK))
    }
}

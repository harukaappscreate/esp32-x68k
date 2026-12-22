//! Chunks: how the moving picture (`crate::scene`) and its sound go to the
//! computer over the serial port, between the text of the log.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! ```text
//! 0x1E body 0x1D          body = kind, number of the chunk, data, sum (u16)
//! ```
//!
//! The body is written without control characters (0x00-0x1F, 0x7F, 0xFF): the
//! serial port of a computer may take them for commands. On macOS, 0x0F in
//! what the board sends makes the system throw away what the page sends, and
//! 0x16 disappears. So every byte is sent as `byte ^ 0x20` (which moves the
//! frequent values out of the way), and what is still one of these, or `}`, as
//! `}` and a second character (`wire`).
//!
//! The sum is that of the bytes before it: rotate left by one, add the byte.
//! All numbers are little endian. Kinds: see `crate::scene`, and
//!
//! - `A` sound for the pictures: number of the first sample (u32, a gap means
//!   lost ones), milliseconds at its end on the clock of the pictures (u32),
//!   samples per second (u16), then left and right (i16 each) in turn. These
//!   chunks are counted on their own.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, AtomicU8, Ordering};

/// Kind and number.
pub(crate) const HEAD: usize = 2;

pub const START: u8 = 0x1E;
pub const STOP: u8 = 0x1D;
const ESCAPE: u8 = b'}';

/// How a byte of the body is sent: one or two bytes (0 = only one).
#[inline(always)]
fn wire(b: u8) -> (u8, u8) {
    match b ^ 0x20 {
        c @ 0x00..=0x1F => (ESCAPE, 0x40 | c),
        0x7F => (ESCAPE, 0x60),
        0xFF => (ESCAPE, 0x61),
        ESCAPE => (ESCAPE, 0x62),
        c => (c, 0),
    }
}

/// The body of a chunk (without the sum), from what is between `START` and
/// `STOP`. `None` if something is missing or changed.
pub fn unwire(sent: &[u8]) -> Option<Vec<u8>> {
    let mut body = Vec::with_capacity(sent.len());
    let mut it = sent.iter();
    while let Some(&c) = it.next() {
        let c = match c {
            ESCAPE => match *it.next()? {
                c @ 0x40..=0x5F => c & 0x1F,
                0x60 => 0x7F,
                0x61 => 0xFF,
                0x62 => ESCAPE,
                _ => return None,
            },
            c => c,
        };
        body.push(c ^ 0x20);
    }
    let n = body.len().checked_sub(2).filter(|&n| n >= HEAD)?;
    let want = u16::from_le_bytes([body[n], body[n + 1]]);
    body.truncate(n);
    (body.iter().fold(0, |s, &b| add(s, b)) == want).then_some(body)
}

#[inline(always)]
fn add(sum: u16, b: u8) -> u16 {
    sum.rotate_left(1).wrapping_add(b as u16)
}

/// Where the bytes for USB come from.
pub trait Chunks {
    /// Begin the next chunk. Returns its length, 0 if there is none; all of
    /// it has to be taken then.
    fn start(&mut self) -> usize;
    /// Take the next `out.len()` bytes of the chunk.
    fn take(&mut self, out: &mut [u8]);
}

/// The most that a chunk with this body (without the sum) can take: start,
/// every byte as two, stop.
const fn most(body: usize) -> usize {
    1 + 2 * (body + 2) + 1
}

/// Call `put` for every byte of the chunk.
#[inline(always)]
fn write(body: &[u8], mut put: impl FnMut(u8)) {
    let sum = body.iter().fold(0, |s, &b| add(s, b)).to_le_bytes();
    put(START);
    for &b in body.iter().chain(&sum) {
        let (c, second) = wire(b);
        put(c);
        if second != 0 {
            put(second);
        }
    }
    put(STOP);
}

/// Finished chunks on their way from one CPU core to the other: a ring of
/// bytes, each chunk behind its length (u16). One side calls `push`, the other
/// one `PipeEnd`'s functions.
///
/// It may live in the ESP32-S3's PSRAM, where atomic instructions other than
/// loads and stores do not work. So nothing else is used here, and there is
/// no `Arc` for it on the board.
pub struct Pipe {
    bytes: Box<[AtomicU8]>,
    /// Bytes taken and put in so far (they wrap).
    head: AtomicU32,
    tail: AtomicU32,
}

impl Pipe {
    /// `size` must be a power of 2.
    pub fn new(size: usize) -> Self {
        assert!(size.is_power_of_two());
        Pipe {
            bytes: (0..size).map(|_| AtomicU8::new(0)).collect(),
            head: AtomicU32::new(0),
            tail: AtomicU32::new(0),
        }
    }

    /// Bytes that wait to be sent.
    pub fn waiting(&self) -> usize {
        self.tail.load(Ordering::Acquire).wrapping_sub(self.head.load(Ordering::Acquire)) as usize
    }

    /// Add a chunk. `false` if there is no room for it.
    pub fn push(&self, body: &[u8]) -> bool {
        if self.waiting() + 2 + most(body.len()) > self.bytes.len() {
            return false;
        }
        let first = self.tail.load(Ordering::Relaxed);
        let mask = self.bytes.len() - 1;
        let mut at = first.wrapping_add(2);
        write(body, |b| {
            self.bytes[at as usize & mask].store(b, Ordering::Relaxed);
            at = at.wrapping_add(1);
        });
        let n = (at.wrapping_sub(first) as u16 - 2).to_le_bytes();
        self.bytes[first as usize & mask].store(n[0], Ordering::Relaxed);
        self.bytes[(first as usize + 1) & mask].store(n[1], Ordering::Relaxed);
        self.tail.store(at, Ordering::Release);
        true
    }
}

/// The end of a `Pipe` where the chunks come out.
pub struct PipeEnd<P: core::ops::Deref<Target = Pipe>>(pub P);

impl<P: core::ops::Deref<Target = Pipe>> PipeEnd<P> {
    pub fn waiting(&self) -> usize {
        self.0.waiting()
    }

    /// Throw away what waits.
    pub fn clear(&mut self) {
        self.0.head.store(self.0.tail.load(Ordering::Acquire), Ordering::Release);
    }
}

impl<P: core::ops::Deref<Target = Pipe>> Chunks for PipeEnd<P> {
    fn start(&mut self) -> usize {
        if self.0.waiting() == 0 {
            return 0;
        }
        let mut n = [0; 2];
        self.take(&mut n);
        u16::from_le_bytes(n) as usize
    }

    fn take(&mut self, out: &mut [u8]) {
        let head = self.0.head.load(Ordering::Relaxed);
        let mask = self.0.bytes.len() - 1;
        for (i, b) in out.iter_mut().enumerate() {
            *b = self.0.bytes[(head as usize + i) & mask].load(Ordering::Relaxed);
        }
        self.0.head.store(head.wrapping_add(out.len() as u32), Ordering::Release);
    }
}

/// The same for one core.
struct Queue {
    bytes: Vec<u8>,
    head: usize,
    len: usize,
}

impl Queue {
    fn new(size: usize) -> Self {
        Queue { bytes: vec![0; size], head: 0, len: 0 }
    }

    fn clear(&mut self) {
        (self.head, self.len) = (0, 0);
    }

    /// Add a chunk. `false` if there is no room for it.
    fn push(&mut self, body: &[u8]) -> bool {
        let cap = self.bytes.len();
        if self.len + 2 + most(body.len()) > cap {
            return false;
        }
        let wrap = |i: usize| if i >= cap { i - cap } else { i };
        let first = wrap(self.head + self.len);
        let mut at = wrap(first + 2);
        write(body, |b| {
            self.bytes[at] = b;
            at = wrap(at + 1);
        });
        let all = if at >= first { at - first } else { at + cap - first };
        let n = ((all - 2) as u16).to_le_bytes();
        self.bytes[first] = n[0];
        self.bytes[wrap(first + 1)] = n[1];
        self.len += all;
        true
    }
}

impl Chunks for Queue {
    fn start(&mut self) -> usize {
        if self.len == 0 {
            return 0;
        }
        let mut n = [0; 2];
        self.take(&mut n);
        u16::from_le_bytes(n) as usize
    }

    fn take(&mut self, out: &mut [u8]) {
        let cap = self.bytes.len();
        let first = out.len().min(cap - self.head);
        out[..first].copy_from_slice(&self.bytes[self.head..self.head + first]);
        let rest = out.len() - first;
        out[first..].copy_from_slice(&self.bytes[..rest]);
        self.head = (self.head + out.len()) % cap;
        self.len -= out.len();
    }
}

/// Turns the sound into chunks.
pub struct Sound {
    rate: u16,
    /// Chunk being filled, behind room for its head.
    chunk: Vec<u8>,
    queue: Queue,
    /// Samples so far (each one for left and right).
    samples: u32,
    serial: u8,
}

impl Sound {
    const HEAD: usize = HEAD + 4 + 4 + 2;
    /// Samples per chunk: 10 ms at 32 kHz.
    pub const SAMPLES: usize = 320;
    const BODY: usize = Self::HEAD + 4 * Self::SAMPLES;

    pub fn new(rate: u16) -> Self {
        let mut chunk = Vec::with_capacity(Self::BODY);
        chunk.resize(Self::HEAD, 0);
        // Room for at least 12 chunks; more would only arrive late.
        Sound { rate, chunk, queue: Queue::new(12 * (2 + most(Self::BODY))), samples: 0, serial: 0 }
    }

    /// Forget what waits (nobody listens, or the computer went away).
    pub fn clear(&mut self) {
        self.queue.clear();
        self.chunk.truncate(Self::HEAD);
    }

    /// Bytes that wait to be sent.
    pub fn waiting(&self) -> usize {
        self.queue.len
    }

    /// More sound, left and right in turn. `ms`: time now.
    pub fn push(&mut self, sound: &[i16], ms: u32) {
        for s in sound.chunks_exact(2) {
            for v in s {
                self.chunk.extend_from_slice(&v.to_le_bytes());
            }
            self.samples = self.samples.wrapping_add(1);
            if self.chunk.len() == Self::BODY {
                let first = self.samples.wrapping_sub(Self::SAMPLES as u32).to_le_bytes();
                self.chunk[..HEAD].copy_from_slice(&[b'A', self.serial]);
                self.chunk[HEAD..HEAD + 4].copy_from_slice(&first);
                self.chunk[HEAD + 4..HEAD + 8].copy_from_slice(&ms.to_le_bytes());
                self.chunk[HEAD + 8..HEAD + 10].copy_from_slice(&self.rate.to_le_bytes());
                // Without room these samples are left out; the numbers show it.
                if self.queue.push(&self.chunk) {
                    self.serial = self.serial.wrapping_add(1);
                }
                self.chunk.truncate(Self::HEAD);
            }
        }
    }
}

impl Chunks for Sound {
    fn start(&mut self) -> usize {
        self.queue.start()
    }

    fn take(&mut self, out: &mut [u8]) {
        self.queue.take(out);
    }
}

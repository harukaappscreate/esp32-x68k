//! A computer (as far as needed) on one side, simulated flash on the other.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use embassy_usb_driver::{
    Bus, ControlPipe, Driver, Endpoint, EndpointAddress, EndpointAllocError, EndpointError, EndpointIn, EndpointInfo,
    EndpointOut, EndpointType, Event, Unsupported,
};
use flashfs::flash::{write_range, Flash, PAGE, SECTOR};
use flashfs::{File, Volume};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::poll_fn;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;
use std::task::Poll;
use usbdrive::cache::{Cache, Flush};
use usbdrive::device::UsbDrive;
use usbdrive::disk::Disk;
use usbdrive::msc::{Drive, BLOCK, PACKET};

const SIZE: usize = 0xCF0000; // the x68k partition

/// NOR flash: programming only clears bits.
struct Sim {
    mem: Vec<u8>,
    erased: Vec<u32>,
    programmed: usize,
    /// A sector that no longer takes data, and one that cannot be read.
    worn: Option<u32>,
    unreadable: Option<u32>,
}

impl Sim {
    fn new(mem: Vec<u8>) -> Sim {
        Sim { erased: vec![0; mem.len() / SECTOR], mem, programmed: 0, worn: None, unreadable: None }
    }
}

impl Flash for Sim {
    fn size(&self) -> u32 {
        self.mem.len() as u32
    }
    fn read(&mut self, o: u32, b: &mut [u8]) -> bool {
        if self.unreadable == Some(o / SECTOR as u32) {
            return false;
        }
        b.copy_from_slice(&self.mem[o as usize..][..b.len()]);
        true
    }
    fn erase_sector(&mut self, o: u32) -> bool {
        assert_eq!(o as usize % SECTOR, 0);
        self.erased[o as usize / SECTOR] += 1;
        self.mem[o as usize..][..SECTOR].fill(0xFF);
        true
    }
    fn program(&mut self, o: u32, d: &[u8]) -> bool {
        assert!(o as usize % PAGE + d.len() <= PAGE, "crosses a page");
        self.programmed += d.len();
        if self.worn != Some(o / SECTOR as u32) {
            for (m, v) in self.mem[o as usize..].iter_mut().zip(d) {
                *m &= v;
            }
        }
        true
    }
}

/// The USB hardware between the two, down to the DATA0/DATA1 toggles.
#[derive(Default)]
struct Usb {
    bus_reset: bool,
    address: u8,
    /// Per endpoint, [OUT, IN].
    open: [bool; 2],
    stalled: [bool; 2],
    toggle: [bool; 2],
    out: Option<Vec<u8>>,
    inp: VecDeque<(bool, Vec<u8>)>,
    setup: Option<[u8; 8]>,
    reply: Vec<u8>,
    /// Control request finished: accepted or refused.
    done: Option<bool>,
}

thread_local! {
    static USB: RefCell<Usb> = RefCell::default();
}

fn usb<R>(f: impl FnOnce(&mut Usb) -> R) -> R {
    USB.with(|u| f(&mut u.borrow_mut()))
}

fn side(ep: EndpointAddress) -> usize {
    assert_eq!(ep.index(), 1);
    ep.is_in() as usize
}

fn reset_toggle(ep: u8) {
    usb(|u| u.toggle[side(EndpointAddress::from(ep))] = false);
}

struct FakeDriver;
struct FakeBus;
struct FakeControl;
struct Ep(EndpointInfo);

impl Ep {
    fn new(ep_type: EndpointType, addr: Option<EndpointAddress>, max_packet_size: u16) -> Ep {
        Ep(EndpointInfo { addr: addr.unwrap(), ep_type, max_packet_size, interval_ms: 0 })
    }
}

impl Driver<'static> for FakeDriver {
    type EndpointOut = Ep;
    type EndpointIn = Ep;
    type ControlPipe = FakeControl;
    type Bus = FakeBus;
    fn alloc_endpoint_out(
        &mut self,
        t: EndpointType,
        a: Option<EndpointAddress>,
        size: u16,
        _: u8,
    ) -> Result<Ep, EndpointAllocError> {
        Ok(Ep::new(t, a, size))
    }
    fn alloc_endpoint_in(
        &mut self,
        t: EndpointType,
        a: Option<EndpointAddress>,
        size: u16,
        _: u8,
    ) -> Result<Ep, EndpointAllocError> {
        Ok(Ep::new(t, a, size))
    }
    fn start(self, size: u16) -> (FakeBus, FakeControl) {
        assert_eq!(size, 64);
        (FakeBus, FakeControl)
    }
}

impl Bus for FakeBus {
    async fn enable(&mut self) {}
    async fn disable(&mut self) {}
    async fn poll(&mut self) -> Event {
        poll_fn(|_| {
            usb(|u| {
                if std::mem::take(&mut u.bus_reset) {
                    // What the hardware driver does by itself.
                    u.open = [false; 2];
                    u.stalled = [false; 2];
                    u.toggle = [false; 2];
                    u.address = 0;
                    Poll::Ready(Event::Reset)
                } else {
                    Poll::Pending
                }
            })
        })
        .await
    }
    fn endpoint_set_enabled(&mut self, ep: EndpointAddress, on: bool) {
        usb(|u| {
            // The hardware may be receiving; closing it then is not reliable.
            assert!(on || ep.is_in() || !u.open[0], "OUT endpoint closed without a bus reset");
            u.open[side(ep)] = on;
            if ep.is_in() {
                u.inp.clear();
            }
        });
    }
    fn endpoint_set_stalled(&mut self, ep: EndpointAddress, on: bool) {
        usb(|u| u.stalled[side(ep)] = on);
    }
    fn endpoint_is_stalled(&mut self, ep: EndpointAddress) -> bool {
        usb(|u| u.stalled[side(ep)])
    }
    async fn remote_wakeup(&mut self) -> Result<(), Unsupported> {
        Err(Unsupported)
    }
}

impl ControlPipe for FakeControl {
    fn max_packet_size(&self) -> usize {
        64
    }
    async fn setup(&mut self) -> [u8; 8] {
        poll_fn(|_| usb(|u| u.setup.take()).map_or(Poll::Pending, Poll::Ready)).await
    }
    async fn data_out(&mut self, _: &mut [u8], _: bool, _: bool) -> Result<usize, EndpointError> {
        unreachable!()
    }
    async fn data_in(&mut self, data: &[u8], first: bool, last: bool) -> Result<(), EndpointError> {
        usb(|u| {
            assert_eq!(first, u.reply.is_empty());
            u.reply.extend(data);
            if last {
                u.done = Some(true);
            }
        });
        Ok(())
    }
    async fn accept(&mut self) {
        usb(|u| u.done = Some(true));
    }
    async fn reject(&mut self) {
        usb(|u| u.done = Some(false));
    }
    async fn accept_set_address(&mut self, a: u8) {
        usb(|u| {
            u.address = a;
            u.done = Some(true);
        });
    }
}

impl Endpoint for Ep {
    fn info(&self) -> &EndpointInfo {
        &self.0
    }
    async fn wait_enabled(&mut self) {
        let s = side(self.0.addr);
        poll_fn(|_| if usb(|u| u.open[s]) { Poll::Ready(()) } else { Poll::Pending }).await
    }
}
impl EndpointOut for Ep {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, EndpointError> {
        poll_fn(|_| {
            usb(|u| {
                if !u.open[0] {
                    return Poll::Ready(Err(EndpointError::Disabled));
                }
                let Some(p) = u.out.take() else { return Poll::Pending };
                if p.len() > buf.len() {
                    return Poll::Ready(Err(EndpointError::BufferOverflow));
                }
                buf[..p.len()].copy_from_slice(&p);
                Poll::Ready(Ok(p.len()))
            })
        })
        .await
    }
}
impl EndpointIn for Ep {
    async fn write(&mut self, buf: &[u8]) -> Result<(), EndpointError> {
        assert!(buf.len() <= PACKET);
        poll_fn(|_| {
            usb(|u| {
                if !u.open[1] {
                    return Poll::Ready(Err(EndpointError::Disabled));
                }
                if !u.inp.is_empty() {
                    return Poll::Pending;
                }
                let t = u.toggle[1];
                u.inp.push_back((t, buf.to_vec()));
                u.toggle[1] = !t;
                Poll::Ready(Ok(()))
            })
        })
        .await
    }
}

struct Computer {
    device: UsbDrive<FakeBus>,
    disk: Rc<RefCell<Disk<Sim>>>,
    now: u64,
    /// Our side of the toggles, [OUT, IN].
    toggle: [bool; 2],
    tag: u32,
}

struct Answer {
    data: Vec<u8>,
    used: usize,
    failed: bool,
}

impl Computer {
    /// Plugged in and set up, as computers do it.
    fn new(flash: Vec<u8>, slots: usize) -> Computer {
        let disk = Rc::new(RefCell::new(Disk::new(Cache::new(Sim::new(flash), slots))));
        let device = UsbDrive::new(FakeDriver, disk.clone(), reset_toggle);
        let mut pc = Computer { device, disk, now: 0, toggle: [false; 2], tag: 7 };
        pc.set_up();
        pc
    }

    fn set_up(&mut self) {
        usb(|u| u.bus_reset = true);
        self.poll();
        assert!(!self.device.configured());
        let d = self.request([0x80, 6, 0, 1, 0, 0, 64, 0]).unwrap();
        assert_eq!((d.len(), d[0], d[7], d[17]), (18, 18, 64, 1));
        self.request([0, 5, 9, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(usb(|u| u.address), 9);
        let c = self.request([0x80, 6, 0, 2, 0, 0, 9, 0]).unwrap();
        assert_eq!((c.len(), c[2]), (9, 32));
        let c = self.request([0x80, 6, 0, 2, 0, 0, 255, 0]).unwrap();
        assert_eq!(c.len(), 32);
        assert_eq!(c[9..18], [9, 4, 0, 0, 2, 8, 6, 0x50, 0]);
        for i in 1..=3 {
            let s = self.request([0x80, 6, i, 3, 9, 4, 255, 0]).unwrap();
            assert_eq!((s[0] as usize, s[1]), (s.len(), 3));
            // The serial number may only have hex digits, at least 12.
            assert!(i < 3 || s.len() >= 26 && s[2..].iter().step_by(2).all(|c| b"0123456789ABCDEF".contains(c)));
        }
        assert!(self.request([0x80, 6, 0, 6, 0, 0, 10, 0]).is_none(), "no high speed");
        self.request([0, 9, 1, 0, 0, 0, 0, 0]).unwrap();
        assert!(self.device.configured());
        self.toggle = [false; 2];
        assert_eq!(self.request([0xA1, 0xFE, 0, 0, 0, 0, 1, 0]).unwrap(), [0]);
    }

    fn poll(&mut self) {
        self.now += 1;
        self.disk.borrow_mut().poll(self.now / 50);
        self.device.poll();
    }

    /// A control request without data for the device. `None`: refused.
    fn request(&mut self, setup: [u8; 8]) -> Option<Vec<u8>> {
        usb(|u| {
            u.setup = Some(setup);
            u.reply.clear();
            u.done = None;
        });
        for _ in 0..10 {
            self.poll();
            if let Some(ok) = usb(|u| u.done) {
                return ok.then(|| usb(|u| std::mem::take(&mut u.reply)));
            }
        }
        panic!("no answer to {setup:02X?}");
    }

    /// `false`: the endpoint is stalled.
    fn send(&mut self, p: &[u8]) -> bool {
        for _ in 0..100_000 {
            let state = usb(|u| {
                assert!(u.open[0]);
                if u.stalled[0] {
                    return Some(false);
                }
                if u.out.is_some() {
                    return None;
                }
                // A packet with the wrong toggle is taken for a repetition.
                if u.toggle[0] == self.toggle[0] {
                    u.out = Some(p.to_vec());
                    u.toggle[0] = !u.toggle[0];
                }
                Some(true)
            });
            if let Some(ok) = state {
                self.toggle[0] ^= ok;
                return ok;
            }
            self.poll();
        }
        panic!("the device takes no data");
    }

    fn receive(&mut self) -> Vec<u8> {
        for _ in 0..100_000 {
            if let Some((t, p)) = usb(|u| u.inp.pop_front()) {
                if t == self.toggle[1] {
                    self.toggle[1] = !t;
                    return p;
                }
            }
            self.poll();
        }
        panic!("the device does not answer");
    }

    /// Reset Recovery of the Bulk-Only Transport.
    fn recover(&mut self) {
        self.request([0x21, 0xFF, 0, 0, 0, 0, 0, 0]).unwrap();
        self.request([2, 1, 0, 0, 0x81, 0, 0, 0]).unwrap();
        self.request([2, 1, 0, 0, 0x01, 0, 0, 0]).unwrap();
        self.toggle = [false; 2];
    }

    /// One command. `send`: data for the device; otherwise `len` bytes are
    /// expected from it.
    fn command(&mut self, cdb: &[u8], len: usize, send: Option<&[u8]>) -> Answer {
        self.tag += 1;
        let len = send.map_or(len, |s| s.len());
        let mut c = b"USBC".to_vec();
        c.extend(self.tag.to_le_bytes());
        c.extend((len as u32).to_le_bytes());
        c.push(if send.is_some() || len == 0 { 0 } else { 0x80 });
        c.push(0);
        c.push(cdb.len() as u8);
        c.extend(cdb);
        c.resize(31, 0);
        assert!(self.send(&c));
        let mut data = vec![];
        if let Some(s) = send {
            for p in s.chunks(PACKET) {
                assert!(self.send(p));
            }
        } else {
            while data.len() < len {
                let p = self.receive();
                assert!(p.len() == PACKET || data.len() + p.len() == len, "short packet in the data");
                data.extend(p);
            }
        }
        let s = self.receive();
        assert_eq!(s.len(), 13);
        assert_eq!(&s[..4], b"USBS");
        assert_eq!(s[4..8], self.tag.to_le_bytes());
        assert!(usb(|u| u.out.is_none() && u.inp.is_empty()), "something is left over");
        let residue = u32::from_le_bytes(s[8..12].try_into().unwrap()) as usize;
        assert!(s[12] <= 1);
        Answer { data, used: len - residue, failed: s[12] == 1 }
    }

    fn sense(&mut self) -> (u8, u8) {
        let a = self.command(&[3, 0, 0, 0, 18, 0], 18, None);
        assert_eq!((a.data[0], a.used, a.failed), (0x70, 18, false));
        (a.data[2], a.data[12])
    }

    fn rw(op: u8, block: usize, count: usize) -> [u8; 10] {
        let (b, n) = ((block as u32).to_be_bytes(), (count as u16).to_be_bytes());
        [op, 0, b[0], b[1], b[2], b[3], 0, n[0], n[1], 0]
    }
    fn read(&mut self, block: usize, count: usize) -> Vec<u8> {
        let a = self.command(&Self::rw(0x28, block, count), count * BLOCK, None);
        assert!(!a.failed && a.used == count * BLOCK);
        a.data
    }
    fn write(&mut self, block: usize, data: &[u8]) {
        let a = self.command(&Self::rw(0x2A, block, data.len() / BLOCK), 0, Some(data));
        assert!(!a.failed && a.used == data.len());
    }
    fn read_all(&mut self) -> Vec<u8> {
        (0..SIZE / BLOCK).step_by(128).flat_map(|b| self.read(b, 128.min(SIZE / BLOCK - b))).collect()
    }
    /// Take the volume, let `change` work on it, write back what changed.
    fn edit(&mut self, img: &Path, seed: u32, change: impl FnOnce(&Path)) -> Vec<u8> {
        let old = self.read_all();
        std::fs::write(img, &old).unwrap();
        change(img);
        let new = std::fs::read(img).unwrap();
        assert_eq!(new.len(), old.len());
        let mut runs: Vec<(usize, usize)> = vec![];
        for b in 0..SIZE / BLOCK {
            let r = b * BLOCK..(b + 1) * BLOCK;
            if old[r.clone()] != new[r] {
                match runs.last_mut() {
                    Some(l) if l.0 + l.1 == b && l.1 < 1 + (b * seed as usize) % 128 => l.1 += 1,
                    _ => runs.push((b, 1)),
                }
            }
        }
        // Any order.
        let mut x = seed;
        for i in (1..runs.len()).rev() {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            runs.swap(i, (x >> 8) as usize % (i + 1));
        }
        for (b, n) in runs {
            self.write(b, &new[b * BLOCK..(b + n) * BLOCK]);
        }
        new
    }
    fn synchronize(&mut self) {
        assert!(!self.command(&[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0], 0, None).failed);
        assert_eq!(self.disk.borrow().cache.unsaved(), 0);
    }
    fn flash(&self) -> Vec<u8> {
        self.disk.borrow_mut().cache.flash().mem.clone()
    }
}

fn noise(seed: u32, n: usize) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 11) as u8
        })
        .collect()
}

fn tool(name: &str, args: &[&str]) -> String {
    let o = Command::new(name).args(args).env("MTOOLS_SKIP_CHECK", "1").output().expect(name);
    let text = String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{name} {args:?}: {text}");
    text
}

fn have_tools() -> bool {
    let ok = ["mcopy", "fsck.fat"].iter().all(|t| Command::new(t).arg("--help").output().is_ok());
    if !ok {
        eprintln!("mtools / dosfstools not installed, skipping");
    }
    ok
}

/// The volume without the 16 KB before it, as `fsck.fat` wants it.
fn check_volume(dir: &Path, flash: &[u8]) {
    let p = dir.join("volume.img");
    std::fs::write(&p, &flash[16384..]).unwrap();
    let text = tool("fsck.fat", &["-n", "-v", p.to_str().unwrap()]);
    assert!(!text.contains("Dirty") && !text.contains("differ"), "{text}");
}

/// Format, copy files over, delete some, copy more; what ends up in flash
/// must be a sound volume with exactly those files.
#[test]
fn files_copied_by_a_computer_arrive_in_flash() {
    if !have_tools() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("usbdrive-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let img = dir.join("disk.img");
    let disk = noise(5, 1_261_568);
    let rom = noise(6, 131_072);
    let other: Vec<u8> = disk.iter().map(|b| b ^ 0x55).collect();
    let long = "超連射 テスト (1).xdf";
    for (name, data) in [("IPLROM.DAT", &rom), ("game.xdf", &disk), (long, &other), ("._game.xdf", &rom)] {
        std::fs::write(dir.join(name), data).unwrap();
    }
    // Old contents: noise, so that every sector needs an erase. A big and a
    // very small cache.
    for (round, slots) in [(1u32, 1500usize), (2, 6)] {
        let mut pc = Computer::new(noise(9, SIZE), slots);
        {
            let mut d = pc.disk.borrow_mut();
            assert!(Volume::mount(&mut d.cache).is_err());
            assert!(flashfs::flash::format(&mut d.cache, SIZE as u32, 0x1234_5678));
            assert!(Volume::mount(&mut d.cache).unwrap().list(&mut d.cache).unwrap().is_empty());
        }
        let copy = |img: &Path, names: &[&str]| {
            let at = format!("{}@@16384", img.display());
            for n in names {
                let from = dir.join(n);
                // mtools takes the names in the locale's encoding.
                let o = Command::new("mcopy")
                    .args(["-o", "-i", &at, from.to_str().unwrap(), "::"])
                    .env("LC_ALL", "C.UTF-8")
                    .output()
                    .unwrap();
                assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            }
        };
        pc.edit(&img, round * 77 + 1, |i| copy(i, &["game.xdf", "IPLROM.DAT", "._game.xdf"]));
        pc.synchronize();
        check_volume(&dir, &pc.flash());
        let at = format!("{}@@16384", img.display());
        let new = pc.edit(&img, round * 77 + 2, |i| {
            tool("mdel", &["-i", &at, "::game.xdf"]);
            copy(i, &[long, "game.xdf"]);
        });
        pc.synchronize();
        let flash = pc.flash();
        assert!(flash == new, "round {round}");
        check_volume(&dir, &flash);
        assert!(pc.read_all() == new);
        // As the firmware sees it after a restart.
        let mut s = Cache::new(Sim::new(flash), 1);
        let vol = Volume::mount(&mut s).unwrap();
        let mut names: Vec<_> = vol.list(&mut s).unwrap().into_iter().map(|e| e.name).collect();
        names.sort();
        assert_eq!(names, ["._game.xdf", "IPLROM.DAT", "game.xdf", long]);
        for (name, data) in [("iplrom.dat", &rom), ("GAME.XDF", &disk), (long, &other)] {
            let e = vol.find(&mut s, name).unwrap().unwrap();
            let f = File::open(&vol, &mut s, &e).unwrap();
            let mut buf = vec![0; e.size as usize];
            assert!(f.read_at(&mut s, 0, &mut buf) && buf == *data, "{name}");
            // Change the file in place.
            assert!(f.write_at(&mut s, 5000, &data[..9000]));
            assert!(f.read_at(&mut s, 0, &mut buf));
            assert!(buf[5000..14000] == data[..9000] && buf[..5000] == data[..5000] && buf[14000..] == data[14000..]);
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Rewriting the same data costs nothing; the file table is stored once, not
/// once per write.
#[test]
fn flash_is_written_as_little_as_possible() {
    let mut pc = Computer::new(vec![0xFF; SIZE], 100);
    let data = noise(3, 128 * BLOCK);
    pc.write(64, &data);
    for i in 0..50u8 {
        pc.write(0, &[i; BLOCK]);
    }
    pc.synchronize();
    {
        let mut d = pc.disk.borrow_mut();
        let f = d.cache.flash();
        assert_eq!(f.erased.iter().sum::<u32>(), 0, "blank flash needs no erase");
        assert_eq!(f.programmed, 128 * BLOCK + 2 * PAGE);
        f.programmed = 0;
    }
    pc.write(64, &data);
    pc.synchronize();
    pc.write(1, &[7; BLOCK]);
    pc.write(1, &[6; BLOCK]);
    pc.synchronize();
    pc.write(1, &[1; BLOCK]);
    pc.synchronize();
    let mut d = pc.disk.borrow_mut();
    let f = d.cache.flash();
    assert_eq!(f.erased.iter().sum::<u32>(), 1, "6 -> 1 needs the only erase");
    assert_eq!(f.programmed, 2 * PAGE + 4 * PAGE);
}

/// The commands computers send when they find a drive, and refusals.
#[test]
fn answers_to_scsi_commands() {
    let mut pc = Computer::new(vec![0xFF; SIZE], 16);
    let a = pc.command(&[0x12, 0, 0, 0, 36, 0], 36, None);
    assert_eq!((a.data[0], a.data[1], a.used, a.failed), (0, 0x80, 36, false));
    assert_eq!(&a.data[8..32], b"X68000  ESP32-S3 DRIVE  ");
    let a = pc.command(&[0x12, 0, 0, 0, 5, 0], 5, None);
    assert_eq!((a.used, a.data[4]), (5, 31));
    assert!(pc.command(&[0x12, 1, 0x83, 0, 255, 0], 255, None).failed);
    assert_eq!(pc.sense(), (5, 0x24));
    assert_eq!(pc.sense(), (0, 0), "asked for once");
    assert!(!pc.command(&[0; 6], 0, None).failed);
    let a = pc.command(&[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], 8, None);
    assert_eq!(u32::from_be_bytes(a.data[..4].try_into().unwrap()) as usize, SIZE / BLOCK - 1);
    assert_eq!(a.data[4..], [0, 0, 2, 0]);
    let a = pc.command(&[0x23, 0, 0, 0, 0, 0, 0, 0, 252, 0], 252, None);
    assert_eq!((a.used, a.data[3], a.data[8], a.data[10]), (12, 8, 2, 2));
    let a = pc.command(&[0x1A, 0, 0x3F, 0, 192, 0], 192, None);
    assert_eq!((a.used, &a.data[..4]), (4, &[3, 0, 0, 0][..]));
    let a = pc.command(&[0xA0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0], 16, None);
    assert_eq!((a.used, a.data[3]), (16, 8));
    // Unknown, with data in either direction and without.
    assert!(pc.command(&[0x9E, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 32, 0, 0], 32, None).failed);
    assert_eq!(pc.sense(), (5, 0x20));
    assert!(pc.command(&[0x55, 0, 0, 0, 0, 0, 0, 0, 100, 0], 0, Some(&[0; 100])).failed);
    assert!(pc.command(&[0xD0, 0, 0, 0, 0, 0], 0, None).failed);
    // Beyond the end.
    let end = SIZE / BLOCK;
    assert!(pc.command(&Computer::rw(0x28, end - 1, 2), 2 * BLOCK, None).failed);
    assert_eq!(pc.sense(), (5, 0x21));
    assert!(pc.command(&Computer::rw(0x2A, end, 9), 0, Some(&[1; 9 * BLOCK])).failed);
    assert_eq!(pc.disk.borrow().cache.unsaved(), 0);
    assert_eq!(pc.read(end - 1, 1), [0xFF; BLOCK]);
    // Lengths that do not fit together must not stop the conversation.
    assert_eq!(pc.command(&Computer::rw(0x28, 0, 1), 3 * BLOCK, None).used, BLOCK);
    assert_eq!(pc.command(&Computer::rw(0x28, 0, 3), 100, None).used, 100);
    assert_eq!(pc.command(&Computer::rw(0x2A, 8, 1), 0, Some(&[1; 5000])).used, BLOCK);
    assert!(pc.command(&Computer::rw(0x2A, 8, 1), 512, None).failed);
    assert!(pc.command(&Computer::rw(0x28, 8, 1), 0, Some(&[1; 512])).failed);
    assert_eq!(pc.read(8, 2), [[1u8; BLOCK], [0xFF; BLOCK]].concat());
    // Eject: stored first, then no medium.
    pc.write(40, &[3; BLOCK]);
    assert!(!pc.command(&[0x1E, 0, 0, 0, 0, 0], 0, None).failed);
    assert!(!pc.command(&[0x1B, 0, 0, 0, 2, 0], 0, None).failed);
    assert!(pc.disk.borrow().ejected());
    assert_eq!(pc.flash()[40 * BLOCK..41 * BLOCK], [3; BLOCK]);
    assert!(pc.command(&[0; 6], 0, None).failed);
    assert_eq!(pc.sense(), (2, 0x3A));
    assert!(pc.command(&Computer::rw(0x28, 0, 1), BLOCK, None).failed);
}

/// A command block that is none: nothing more until the reset request.
#[test]
fn broken_command_block_waits_for_reset() {
    let mut pc = Computer::new(vec![0xFF; SIZE], 16);
    for bad in [&b"USBX"[..], &[0; 31], &[0x55; 64]] {
        assert!(pc.send(bad));
        for _ in 0..10 {
            pc.poll();
        }
        assert!(!pc.send(&[0; 31]), "must be stalled");
        // Clearing the stall is not enough.
        pc.request([2, 1, 0, 0, 0x01, 0, 0, 0]).unwrap();
        assert_eq!(pc.request([0x82, 0, 0, 0, 0x01, 0, 2, 0]).unwrap(), [1, 0]);
        assert_eq!(pc.request([0x82, 0, 0, 0, 0x81, 0, 2, 0]).unwrap(), [1, 0]);
        pc.recover();
        assert_eq!(pc.request([0x82, 0, 0, 0, 0x81, 0, 2, 0]).unwrap(), [0, 0]);
        assert!(!pc.command(&[0; 6], 0, None).failed);
    }
}

/// The computer gives up in the middle of a command, in every way it can,
/// and starts over.
#[test]
fn interrupted_commands_leave_nothing_behind() {
    let mut pc = Computer::new(vec![0xFF; SIZE], 16);
    let mut write = b"USBCabcd".to_vec();
    write.extend(4096u32.to_le_bytes());
    write.extend([0, 0, 10]);
    write.extend(Computer::rw(0x2A, 5, 8));
    write.resize(31, 0);
    let mut read = write.clone();
    read[12] = 0x80;
    read[15] = 0x28;
    for (cbw, packets) in [(&write, 0), (&write, 1), (&write, 7), (&write, 40), (&read, 0), (&read, 1), (&read, 30)] {
        for how in 0..3 {
            assert!(pc.send(cbw));
            for _ in 0..packets {
                if cbw[12] == 0 {
                    assert!(pc.send(&[0x33; PACKET]));
                } else {
                    pc.receive();
                }
            }
            match how {
                0 => pc.recover(),
                1 => pc.set_up(),
                // Unplugged and plugged into another computer.
                _ => {
                    for _ in 0..3 {
                        pc.poll();
                    }
                    pc.set_up();
                }
            }
            assert!(!pc.command(&[0; 6], 0, None).failed);
            assert_eq!(pc.read(1000, 1), [0xFF; BLOCK]);
        }
    }
}

/// Changing any range directly, as saving a floppy does.
#[test]
fn write_range_changes_only_the_range() {
    let old = noise(4, 16 * SECTOR);
    let (mut a, mut b) = ([0; SECTOR], [0; SECTOR]);
    for (offset, len) in [(0, 1), (100, 9000), (4096, 4096), (8191, 2), (16 * SECTOR - 700, 700), (5, 0)] {
        let mut f = Sim::new(old.clone());
        let data = noise(offset as u32 + 77, len);
        assert!(write_range(&mut f, offset as u32, &data, &mut a, &mut b));
        let mut want = old.clone();
        want[offset..offset + len].copy_from_slice(&data);
        assert!(f.mem == want);
    }
    let mut f = Sim::new(old.clone());
    assert!(!write_range(&mut f, 16 * SECTOR as u32 - 1, &[0; 2], &mut a, &mut b));
    assert!(!write_range(&mut f, u32::MAX, &[0; 2], &mut a, &mut b));
    assert!(f.mem == old);
    f.worn = Some(3);
    assert!(!write_range(&mut f, 3 * SECTOR as u32, &[0xA5; 300], &mut a, &mut b));
}

/// Clearing a halt, choosing the configuration or the interface again: the
/// computer starts at DATA0, so the device must too.
#[test]
fn toggles_follow_the_computer() {
    let mut pc = Computer::new(vec![0xFF; SIZE], 16);
    for round in 0..8 {
        // One packet each way (command, status), or two.
        for _ in 0..1 + round % 2 {
            assert!(!pc.command(&[0; 6], 0, None).failed);
        }
        match round / 2 {
            0 => {
                pc.request([2, 1, 0, 0, 0x01, 0, 0, 0]).unwrap();
                pc.toggle[0] = false;
            }
            1 => {
                pc.request([2, 1, 0, 0, 0x81, 0, 0, 0]).unwrap();
                pc.toggle[1] = false;
            }
            2 => {
                pc.request([0, 9, 1, 0, 0, 0, 0, 0]).unwrap();
                pc.toggle = [false; 2];
            }
            _ => {
                pc.request([1, 11, 0, 0, 0, 0, 0, 0]).unwrap();
                pc.toggle = [false; 2];
            }
        }
        assert!(!pc.command(&[0; 6], 0, None).failed);
    }
}

/// Stored by itself when the computer is quiet, and the computer is not kept
/// waiting for ever.
#[test]
fn stores_when_quiet() {
    let mut pc = Computer::new(vec![0; SIZE], 1000);
    pc.write(0, &noise(1, 100 * BLOCK));
    assert_eq!(pc.disk.borrow().cache.unsaved(), 13 * SECTOR);
    let s = pc.disk.borrow_mut().poll(pc.now / 50);
    assert_eq!((s.unsaved, s.peak, s.ejected), (13 * SECTOR, 13 * SECTOR, false));
    let start = pc.now;
    while pc.disk.borrow().cache.unsaved() > 0 {
        pc.poll();
    }
    assert!(pc.now - start > 600 * 50);
    let s = pc.disk.borrow_mut().poll(pc.now / 50);
    assert_eq!((s.unsaved, s.peak, s.failures), (0, 0, 0));
    assert_eq!(pc.flash()[..100 * BLOCK], noise(1, 100 * BLOCK));
    // One step takes 3 s here: answered after the limit, stored later.
    let mut d = pc.disk.borrow_mut();
    for b in 0..20 {
        assert!(d.write(b * 8, &[b as u8; BLOCK]));
    }
    let mut now = pc.now / 50;
    let mut steps = 0;
    while !d.sync() {
        now += 3000;
        d.poll(now);
        steps += 1;
    }
    assert!(steps == 3 && d.cache.unsaved() > 0);
    d.eject();
    while d.poll(now).unsaved > 0 {}
    assert!((0..20).all(|b| d.cache.flash().mem[b * SECTOR..][..BLOCK] == [b as u8; BLOCK]));
}

/// Flash that fails is reported, and does not lose other sectors.
#[test]
fn flash_errors_are_reported() {
    let mut pc = Computer::new(vec![0; SIZE], 4);
    pc.disk.borrow_mut().cache.flash().unreadable = Some(9);
    assert!(pc.command(&Computer::rw(0x28, 8 * 8, 16), 16 * BLOCK, None).failed);
    assert_eq!(pc.sense(), (3, 0x11));
    assert!(pc.command(&Computer::rw(0x2A, 8 * 9 + 1, 1), 0, Some(&[1; BLOCK])).failed);
    assert_eq!(pc.sense(), (3, 0x0C));
    pc.disk.borrow_mut().cache.flash().unreadable = None;
    pc.disk.borrow_mut().cache.flash().worn = Some(2);
    for s in 0..4 {
        pc.write(s * 8, &[s as u8 + 1; SECTOR]);
    }
    let mut results = vec![];
    loop {
        match pc.disk.borrow_mut().cache.flush_step() {
            Flush::Clean => break,
            r => results.push(matches!(r, Flush::Failed(o) if o == 2 * SECTOR as u32)),
        }
    }
    assert_eq!(results, [false, false, true, false]);
    assert_eq!(pc.disk.borrow().cache.failures, 1);
    let f = pc.flash();
    for s in [0, 1, 3] {
        assert_eq!(f[s * SECTOR..(s + 1) * SECTOR], [s as u8 + 1; SECTOR]);
    }
    for i in 0..40 {
        pc.write((20 + i) * 8, &[i as u8; BLOCK]);
    }
    pc.synchronize();
}

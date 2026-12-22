//! PC frontend (headless): boots the emulator, feeds keys, writes the screen
//! as PNG and as text.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

mod png;
mod video;

use std::time::Instant;
use x68k_core::host::{Display, Input, KeyEvent};
use x68k_core::keyboard::{ascii_to_key, KEY_SHIFT};
use x68k_core::render;
use x68k_core::{Config, DateTime, Machine};

struct Args {
    rom: String,
    cgrom: Option<String>,
    fd: [Option<String>; 2],
    frames: u64,
    png: Option<String>,
    text: bool,
    keys: Option<String>,
    key_start: u64,
    /// (frame, port, JOY_* bits), sorted by frame.
    joy: Vec<(u64, usize, u8)>,
    trace_iocs: bool,
    stats: bool,
    ram_mb: u32,
    until_text: Option<String>,
    bench: bool,
    profile: bool,
    /// Profile these frames (from, to) instead of the standard window.
    profile_frames: Option<(u64, u64)>,
    lcd_png: Option<String>,
    wav: Option<String>,
    wav_start: u64,
    video: Option<String>,
    /// First frame of the sound and the video.
    video_start: u64,
}

fn usage() -> ! {
    eprintln!(
        "usage: x68k-pc --rom IPLROM.DAT [--cgrom CGROM.DAT] [--fd0 DISK.XDF] [--fd1 DISK.XDF]\n\
         \x20              [--frames N] [--png out.png] [--text] [--keys STR] [--key-start FRAME]\n\
         \x20              [--until-text STR] [--trace-iocs] [--stats] [--ram MB] [--bench] [--profile]\n\
         \x20              [--profile-frames FROM:TO]  (instruction and memory mix of those frames)\n\
         \x20              [--joy FRAME:PORT:BITS,...]  (joystick state from that frame on; bits in hex:\n\
         \x20               01 up, 02 down, 04 left, 08 right, 20 A, 40 B)\n\
         \x20              [--lcd-png PREFIX]  (PREFIX_fit.png / PREFIX_crop.png: what a 320x240 panel shows)\n\
         \x20              [--wav out.wav] [--wav-start FRAME]  (48 kHz stereo 16-bit PCM)\n\
         \x20              [--video out.mp4] [--video-start FRAME]  (with sound, 60 pictures/s; needs ffmpeg)\n\n\
         --bench: boot 900 frames (Human68k reaches A> at about frame 540), then\n\
         \x20        time 600 frames at the prompt. Same condition as on the ESP32."
    );
    std::process::exit(2)
}

/// "900:1:20,910:1:00" -> joystick states by frame.
fn parse_joy(v: &str) -> Option<Vec<(u64, usize, u8)>> {
    let mut out = Vec::new();
    for item in v.split(',') {
        let p: Vec<&str> = item.split(':').collect();
        let [frame, port, bits] = p[..] else { return None };
        let port = match port {
            "1" => 0,
            "2" => 1,
            _ => return None,
        };
        out.push((frame.parse().ok()?, port, u8::from_str_radix(bits, 16).ok()?));
    }
    out.sort_by_key(|e| e.0);
    Some(out)
}

fn parse_args() -> Args {
    let mut a = Args {
        rom: String::new(),
        cgrom: None,
        fd: [None, None],
        frames: 600,
        png: None,
        text: false,
        keys: None,
        key_start: 0,
        joy: Vec::new(),
        trace_iocs: false,
        stats: false,
        ram_mb: 2,
        until_text: None,
        bench: false,
        profile: false,
        profile_frames: None,
        lcd_png: None,
        wav: None,
        wav_start: 0,
        video: None,
        video_start: 0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = || it.next().unwrap_or_else(|| usage());
        match arg.as_str() {
            "--rom" => a.rom = val(),
            "--cgrom" => a.cgrom = Some(val()),
            "--fd0" => a.fd[0] = Some(val()),
            "--fd1" => a.fd[1] = Some(val()),
            "--frames" => a.frames = val().parse().unwrap_or_else(|_| usage()),
            "--png" => a.png = Some(val()),
            "--text" => a.text = true,
            "--keys" => a.keys = Some(val().replace("\\n", "\n")),
            "--joy" => a.joy = parse_joy(&val()).unwrap_or_else(|| usage()),
            "--key-start" => a.key_start = val().parse().unwrap_or_else(|_| usage()),
            "--until-text" => a.until_text = Some(val()),
            "--trace-iocs" => a.trace_iocs = true,
            "--stats" => a.stats = true,
            "--bench" => a.bench = true,
            "--profile" => a.profile = true,
            "--profile-frames" => {
                let v = val();
                let range = v.split_once(':').and_then(|(f, t)| Some((f.parse().ok()?, t.parse().ok()?)));
                a.profile_frames = Some(range.unwrap_or_else(|| usage()));
            }
            "--lcd-png" => a.lcd_png = Some(val()),
            "--wav" => a.wav = Some(val()),
            "--wav-start" => a.wav_start = val().parse().unwrap_or_else(|_| usage()),
            "--video" => a.video = Some(val()),
            "--video-start" => a.video_start = val().parse().unwrap_or_else(|_| usage()),
            "--ram" => a.ram_mb = val().parse().unwrap_or_else(|_| usage()),
            _ => usage(),
        }
    }
    if a.rom.is_empty() {
        usage();
    }
    a
}

/// Types a string: each character becomes press/release events, spread
/// over frames so that the keyboard queue never overruns.
struct ScriptInput {
    events: std::collections::VecDeque<KeyEvent>,
}

impl ScriptInput {
    fn new(s: &str) -> Self {
        let mut events = std::collections::VecDeque::new();
        for c in s.chars() {
            if let Some((code, shift)) = ascii_to_key(c) {
                if shift {
                    events.push_back(KeyEvent { code: KEY_SHIFT, pressed: true });
                }
                events.push_back(KeyEvent { code, pressed: true });
                events.push_back(KeyEvent { code, pressed: false });
                if shift {
                    events.push_back(KeyEvent { code: KEY_SHIFT, pressed: false });
                }
            }
        }
        ScriptInput { events }
    }
}

impl Input for ScriptInput {
    fn poll(&mut self) -> Option<KeyEvent> {
        self.events.pop_front()
    }
}

/// Collects a frame for PNG output.
struct FrameGrab {
    w: u32,
    h: u32,
    rgb: Vec<u8>,
}

impl Display for FrameGrab {
    fn begin_frame(&mut self, w: u32, h: u32) {
        self.w = w;
        self.h = h;
        self.rgb = vec![0; (w * h * 3) as usize];
    }
    fn line(&mut self, y: u32, px: &[u16]) {
        for (x, &p) in px.iter().enumerate() {
            let o = ((y * self.w) as usize + x) * 3;
            let r = ((p >> 11) & 31) as u8;
            let g = ((p >> 5) & 63) as u8;
            let b = (p & 31) as u8;
            self.rgb[o] = (r << 3) | (r >> 2);
            self.rgb[o + 1] = (g << 2) | (g >> 4);
            self.rgb[o + 2] = (b << 3) | (b >> 2);
        }
    }
    fn end_frame(&mut self) {}
}

/// Speed measurement under a fixed condition: power on, run 900 frames
/// (Human68k is at the A> prompt by then), then time 600 frames.
fn bench(m: &mut Machine) {
    for _ in 0..900 {
        m.run_frame(2_000_000);
    }
    let c0 = m.cycles();
    let t0 = Instant::now();
    for _ in 0..600 {
        m.run_frame(2_000_000);
    }
    let dt = t0.elapsed().as_secs_f64();
    let cyc = m.cycles() - c0;
    println!(
        "bench: 600 frames, {} cycles ({:.2} s emulated) in {:.3} s host => {:.0} kHz ({:.1}% of a 10 MHz X68000)",
        cyc,
        cyc as f64 / 1e7,
        dt,
        cyc as f64 / dt / 1000.0,
        cyc as f64 / dt / 1e5
    );
}

#[derive(Default)]
struct MemCounts {
    iplrom: u64,
    ram_low: u64,
    ram_hi: u64,
    io: u64,
    tvram: u64,
    gvram: u64,
    cgrom: u64,
    sram: u64,
    other: u64,
}

impl MemCounts {
    fn record(&mut self, addr: u32, ram_size: u32) {
        let a = addr & 0xFF_FFFF;
        match a {
            0xFE0000..=0xFFFFFF => self.iplrom += 1,
            x if x < 0x002000 => self.ram_low += 1,
            x if x < ram_size => self.ram_hi += 1,
            0xE80000..=0xECFFFF => self.io += 1,
            0xE00000..=0xE7FFFF => self.tvram += 1,
            0xC00000..=0xDFFFFF => self.gvram += 1,
            0xF00000..=0xFBFFFF => self.cgrom += 1,
            0xED0000..=0xED3FFF => self.sram += 1,
            _ => self.other += 1,
        }
    }

    fn total(&self) -> u64 {
        self.iplrom + self.ram_low + self.ram_hi + self.io + self.tvram + self.gvram + self.cgrom + self.sram + self.other
    }
}

struct CountingBus<'a> {
    inner: &'a mut x68k_core::bus::X68kBus,
    counts: MemCounts,
}

impl m68k::Bus for CountingBus<'_> {
    fn read_byte(&mut self, addr: u32) -> Result<u8, m68k::BusError> {
        self.counts.record(addr, self.inner.ram_size);
        self.inner.read_byte(addr)
    }
    fn read_word(&mut self, addr: u32) -> Result<u16, m68k::BusError> {
        self.counts.record(addr, self.inner.ram_size);
        self.inner.read_word(addr)
    }
    fn write_byte(&mut self, addr: u32, val: u8) -> Result<(), m68k::BusError> {
        self.counts.record(addr, self.inner.ram_size);
        self.inner.write_byte(addr, val)
    }
    fn write_word(&mut self, addr: u32, val: u16) -> Result<(), m68k::BusError> {
        self.counts.record(addr, self.inner.ram_size);
        self.inner.write_word(addr, val)
    }
    fn reset_instruction(&mut self) {
        self.inner.reset_instruction();
    }
    fn int_ack(&mut self, level: u8) -> m68k::IntAck {
        self.inner.int_ack(level)
    }
    fn set_time(&mut self, now: u64) {
        self.inner.set_time(now);
    }
    fn deadline(&self) -> u64 {
        self.inner.deadline()
    }
    fn start_slice(&mut self, base: u64, span: u32) {
        self.inner.start_slice(base, span);
    }
    fn slice_limit(&self) -> u32 {
        self.inner.slice_limit()
    }
    fn read_byte_at(&mut self, addr: u32, delta: u32) -> Result<u8, m68k::BusError> {
        self.counts.record(addr, self.inner.ram_size);
        self.inner.read_byte_at(addr, delta)
    }
    fn read_word_at(&mut self, addr: u32, delta: u32) -> Result<u16, m68k::BusError> {
        self.counts.record(addr, self.inner.ram_size);
        self.inner.read_word_at(addr, delta)
    }
    fn write_byte_at(&mut self, addr: u32, val: u8, delta: u32) -> Result<(), m68k::BusError> {
        self.counts.record(addr, self.inner.ram_size);
        self.inner.write_byte_at(addr, val, delta)
    }
    fn write_word_at(&mut self, addr: u32, val: u16, delta: u32) -> Result<(), m68k::BusError> {
        self.counts.record(addr, self.inner.ram_size);
        self.inner.write_word_at(addr, val, delta)
    }
}

fn group_name(g: usize) -> &'static str {
    match g {
        0x0 => "0000 imm/bit",
        0x1 => "0001 MOVE.B",
        0x2 => "0010 MOVE.L",
        0x3 => "0011 MOVE.W",
        0x4 => "0100 misc",
        0x5 => "0101 ADDQ/SUBQ/Scc/DBcc",
        0x6 => "0110 Bcc/BSR/BRA",
        0x7 => "0111 MOVEQ",
        0x8 => "1000 OR/DIV/SBCD",
        0x9 => "1001 SUB/SUBX",
        0xA => "1010 Line-A",
        0xB => "1011 CMP/EOR",
        0xC => "1100 AND/MUL/ABCD/EXG",
        0xD => "1101 ADD/ADDX",
        0xE => "1110 shift/rotate",
        0xF => "1111 Line-F",
        _ => "?",
    }
}

struct WindowProfile {
    cycles: u64,
    instrs: u64,
    pc_rom: u64,
    pc_ram: u64,
    pc_other: u64,
    groups: [u64; 16],
    mem: MemCounts,
}

fn profile_window(m: &mut Machine, frames: u64) -> WindowProfile {
    let mut p = WindowProfile {
        cycles: 0,
        instrs: 0,
        pc_rom: 0,
        pc_ram: 0,
        pc_other: 0,
        groups: [0; 16],
        mem: MemCounts::default(),
    };
    let c0 = m.cpu.cycles;
    for _ in 0..frames {
        m.bus.frame_ready = false;
        let limit = m.cpu.cycles + 2_000_000;
        while !m.bus.frame_ready && m.cpu.cycles < limit {
            let now = m.cpu.cycles;
            m.bus.process_events(now);
            m.cpu.set_ipl(m.bus.ipl);
            m68k::Bus::set_time(&mut m.bus, now);
            let pc = m.cpu.pc & 0xFF_FFFF;
            if pc >= 0xFE0000 {
                p.pc_rom += 1;
            } else if pc < m.bus.ram_size {
                p.pc_ram += 1;
            } else {
                p.pc_other += 1;
            }
            let mut cb = CountingBus { inner: &mut m.bus, counts: std::mem::take(&mut p.mem) };
            m.cpu.step(&mut cb);
            p.mem = cb.counts;
            p.instrs += 1;
            p.groups[((m.cpu.ir >> 12) & 0xF) as usize] += 1;
        }
    }
    p.cycles = m.cpu.cycles - c0;
    p
}

fn print_profile(label: &str, p: &WindowProfile) {
    let avg_cyc = p.cycles as f64 / p.instrs.max(1) as f64;
    let total_pc = (p.pc_rom + p.pc_ram + p.pc_other).max(1) as f64;
    println!("=== profile: {} ===", label);
    println!(
        "cycles={} instrs={} avg_cycles/instr={:.2}",
        p.cycles, p.instrs, avg_cyc
    );
    println!(
        "PC fetch: IPL-ROM {:.2}% ({}) | RAM {:.2}% ({}) | other {:.2}% ({})",
        p.pc_rom as f64 * 100.0 / total_pc,
        p.pc_rom,
        p.pc_ram as f64 * 100.0 / total_pc,
        p.pc_ram,
        p.pc_other as f64 * 100.0 / total_pc,
        p.pc_other
    );
    let mt = p.mem.total().max(1) as f64;
    println!("Memory accesses (total={}):", p.mem.total());
    for (name, v) in [
        ("IPL-ROM ($FE0000-$FFFFFF)", p.mem.iplrom),
        ("RAM low ($000000-$001FFF)", p.mem.ram_low),
        ("RAM hi  ($002000-ram_end)", p.mem.ram_hi),
        ("I/O     ($E80000-$ECFFFF)", p.mem.io),
        ("TVRAM   ($E00000-$E7FFFF)", p.mem.tvram),
        ("GVRAM   ($C00000-$DFFFFF)", p.mem.gvram),
        ("CGROM   ($F00000-$FBFFFF)", p.mem.cgrom),
        ("SRAM    ($ED0000-$ED3FFF)", p.mem.sram),
        ("other", p.mem.other),
    ] {
        if v > 0 {
            println!("  {:26} {:10} ({:6.2}%)", name, v, v as f64 * 100.0 / mt);
        }
    }
    let mut order: Vec<(usize, u64)> = p.groups.iter().copied().enumerate().collect();
    order.sort_by(|a, b| b.1.cmp(&a.1));
    println!("Opcode groups (top-down):");
    for (g, c) in order {
        if c > 0 {
            println!("  {:24} {:10} ({:6.2}%)", group_name(g), c, c as f64 * 100.0 / p.instrs.max(1) as f64);
        }
    }
}

fn machine_with_disks(cfg: Config, rom: &[u8], cgrom: Option<&[u8]>, fd_paths: &[Option<String>; 2]) -> Machine {
    let mut m = Machine::new(cfg, rom, cgrom);
    for (i, f) in fd_paths.iter().enumerate() {
        if let Some(path) = f {
            let data = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {}", path, e));
            m.insert_floppy(i, Box::new(data), false);
        }
    }
    m
}

fn profile(cfg: Config, rom: &[u8], cgrom: Option<&[u8]>, fd_paths: &[Option<String>; 2]) {
    let make = || machine_with_disks(cfg, rom, cgrom, fd_paths);

    let mut m = make();
    let boot = profile_window(&mut m, 900);
    let steady = profile_window(&mut m, 600);
    print_profile("boot (frames 0..900)", &boot);
    print_profile("Human68k A> steady (frames 900..1500)", &steady);

    let mut m2 = make();
    for _ in 0..900 {
        m2.run_frame(2_000_000);
    }
    let w0 = m2.bus.stats.event_wakeups;
    let c0 = m2.cycles();
    for _ in 0..600 {
        m2.run_frame(2_000_000);
    }
    let dw = m2.bus.stats.event_wakeups - w0;
    let dc = m2.cycles() - c0;
    println!("=== event wakeups (run_frame, frames 900..1500) ===");
    println!(
        "cycles={} wakeups={} avg_cycles/wakeup={:.1} (io_reads={} io_writes={})",
        dc,
        dw,
        dc as f64 / dw.max(1) as f64,
        m2.bus.stats.io_reads,
        m2.bus.stats.io_writes
    );
    println!("MFP regs {:02X?}", m2.bus.mfp.debug_regs());
    println!("VC r0={:04X} r1={:04X} r2={:04X}", m2.bus.vc.r0, m2.bus.vc.r1, m2.bus.vc.r2);
}

fn host_date() -> DateTime {
    // Days since 1970-01-01 (UTC) to a civil date.
    let secs =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) + 9 * 3600;
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let y = (yoe + era * 400 + if m <= 2 { 1 } else { 0 }) as u16;
    DateTime {
        year: y,
        month: m,
        day: d,
        weekday: ((days + 4).rem_euclid(7)) as u8,
        hour: (rem / 3600) as u8,
        minute: ((rem / 60) % 60) as u8,
        second: (rem % 60) as u8,
    }
}

fn main() {
    let args = parse_args();
    let rom = std::fs::read(&args.rom).unwrap_or_else(|e| panic!("{}: {}", args.rom, e));
    let cgrom = args.cgrom.as_ref().map(|p| std::fs::read(p).unwrap_or_else(|e| panic!("{}: {}", p, e)));
    let cfg = Config { ram_size: args.ram_mb * 1024 * 1024, date: host_date() };
    if let Some((from, to)) = args.profile_frames {
        let mut m = machine_with_disks(cfg, &rom, cgrom.as_deref(), &args.fd);
        for _ in 0..from {
            m.run_frame(2_000_000);
        }
        let p = profile_window(&mut m, to.saturating_sub(from));
        print_profile(&format!("frames {from}..{to}"), &p);
        return;
    }
    if args.profile {
        profile(cfg, &rom, cgrom.as_deref(), &args.fd);
        return;
    }
    let mut m = Machine::new(cfg, &rom, cgrom.as_deref());
    for (i, f) in args.fd.iter().enumerate() {
        if let Some(path) = f {
            let data = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {}", path, e));
            if !m.insert_floppy(i, Box::new(data), false) {
                eprintln!("{}: unknown disk image format", path);
            }
        }
    }
    if args.bench {
        bench(&mut m);
        return;
    }
    let mut input = args.keys.as_deref().map(ScriptInput::new);
    let mut console: Vec<u8> = Vec::new();
    let wav_rate = 48_000u32;
    let mut wav_samples: Vec<i16> = Vec::new();
    let mut frame_pcm: Vec<i16> = Vec::new();
    let sound = args.wav.is_some() || args.video.is_some();
    // The WAV file starts with the video if there is one.
    let sound_start = if args.video.is_some() { args.video_start } else { args.wav_start };
    let mut video: Option<video::Video> = None;
    if sound {
        m.enable_audio(wav_rate);
    }
    let start = Instant::now();
    let mut frames = 0u64;
    let mut iocs_counts = std::collections::BTreeMap::<u8, u64>::new();
    while frames < args.frames {
        if args.trace_iocs {
            // Slow path: one instruction at a time, watching IOCS calls.
            m.bus.frame_ready = false;
            let limit = m.cycles() + 2_000_000;
            while !m.bus.frame_ready && m.cycles() < limit {
                let pc = m.cpu.pc;
                if m.bus.peek_word(pc) == 0x4E4F {
                    let f = m.cpu.d[0] as u8;
                    *iocs_counts.entry(f).or_default() += 1;
                    match f {
                        0x20 => console.push(m.cpu.d[1] as u8),
                        0x21 => {
                            let mut a = m.cpu.a[1];
                            for _ in 0..256 {
                                let b = m.bus.peek_byte(a);
                                if b == 0 {
                                    break;
                                }
                                console.push(b);
                                a += 1;
                            }
                        }
                        _ => {}
                    }
                }
                m.step();
            }
        } else {
            m.run_frame(2_000_000);
        }
        frames += 1;
        for &(_, port, bits) in args.joy.iter().filter(|e| e.0 == frames) {
            m.set_joy(port, bits);
        }
        if sound {
            frame_pcm.clear();
            m.render_audio(&mut frame_pcm);
            // The sound of a frame comes before the picture at its end.
            if frames > sound_start || (frames == sound_start && args.video.is_none()) {
                wav_samples.extend_from_slice(&frame_pcm);
            }
        }
        if let Some(path) = args.video.as_deref().filter(|_| frames >= args.video_start) {
            let v = video.get_or_insert_with(|| video::Video::new(path, m.cycles()));
            if v.due(m.cycles()) {
                let mut g = FrameGrab { w: 0, h: 0, rgb: vec![] };
                x68k_core::host::present(&m, &mut g);
                v.picture(m.cycles(), g.w as usize, g.h as usize, &g.rgb);
            }
        }
        if frames >= args.key_start {
            if let Some(inp) = input.as_mut() {
                // One event per 4 frames keeps press and release apart.
                if frames % 4 == 0 {
                    if let Some(e) = inp.poll() {
                        m.key(e.code, e.pressed);
                    }
                }
            }
        }
        if let Some(t) = &args.until_text {
            if frames % 30 == 0 {
                let lines = render::scrape_text(&m.bus, 96, 32);
                if lines.iter().any(|l| l.contains(t.as_str())) {
                    eprintln!("found {:?} at frame {}", t, frames);
                    break;
                }
            }
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let emu_secs = m.cycles() as f64 / 10_000_000.0;
    eprintln!(
        "frames {} cycles {} ({:.2} s emulated) in {:.2} s host: {:.1}x real time, {:.0} kHz",
        frames,
        m.cycles(),
        emu_secs,
        elapsed,
        emu_secs / elapsed,
        m.cycles() as f64 / elapsed / 1000.0
    );
    if args.stats {
        let b = &m.bus;
        eprintln!(
            "pc={:06X} sr={:04X} halted={} stopped={} ipl={}",
            m.cpu.pc,
            m.cpu.sr(),
            m.cpu.halted,
            m.cpu.stopped,
            b.ipl
        );
        eprintln!(
            "bus errors {} (last {:06X}), io reads {} writes {}",
            b.stats.bus_errors, b.stats.last_bus_error, b.stats.io_reads, b.stats.io_writes
        );
        eprintln!("crtc frames {} R20={:04X} size {:?}", b.crtc.frame_count, b.crtc.regs[20], render::screen_size(b));
        eprintln!("fdc sectors read {} written {}", b.fdc.sectors_read, b.fdc.sectors_written);
        eprintln!("mfp regs {:02X?}", b.mfp.debug_regs());
        eprintln!("vc r0={:04X} r1={:04X} r2={:04X}", b.vc.r0, b.vc.r1, b.vc.r2);
        eprintln!("sram head {:02X?}", &b.mem.sram[..32]);
        let active_sprites = (0..128).filter(|&i| (b.sprite.regs[i * 4 + 3] & 3) != 0).count();
        let pcg_nz = b.sprite.pcg.iter().filter(|&&x| x != 0).count();
        eprintln!(
            "sprite: active={}/128 pcg_nz={}/{} ctrl={:04X?}",
            active_sprites,
            pcg_nz,
            b.sprite.pcg.len(),
            b.sprite.ctrl
        );
        let gvram_nz = (0..x68k_core::bus::GVRAM_WORDS).filter(|&i| b.mem.gvram_word(i) != 0).count();
        let gpal_nz = b.vc.palette[..256].iter().filter(|&&x| x != 0).count();
        let tpal_nz = b.vc.palette[256..].iter().filter(|&&x| x != 0).count();
        eprintln!(
            "video: crtc_r09={:04X} gvram_nz={}/{} pal_nz(gr={},tx={})",
            b.crtc.regs[9],
            gvram_nz,
            x68k_core::bus::GVRAM_WORDS,
            gpal_nz,
            tpal_nz
        );
        let ch3 = b.dmac.ch[3];
        eprintln!(
            "audio: opm_writes={} opm_keyons={} opm_r14={:02X} opm_timer_active={} adpcm_playing={} adpcm_bytes={} ppi_rate={} ppi_pan={} dmac3 csr={:02X} ocr={:02X} mtc={} btc={}",
            b.opm.writes,
            b.opm.keyon_count,
            b.opm.regs[0x14],
            b.opm.next_event() != u64::MAX,
            b.adpcm.playing,
            b.adpcm.bytes_played,
            b.ppi.adpcm_rate(),
            b.ppi.adpcm_pan(),
            ch3.csr,
            ch3.ocr,
            ch3.mtc,
            ch3.btc
        );
        if !iocs_counts.is_empty() {
            eprintln!("iocs calls {:02X?}", iocs_counts);
        }
    }
    if args.trace_iocs && !console.is_empty() {
        // Raw bytes (Shift_JIS) so that the console can be decoded outside.
        std::fs::write("iocs_console.bin", &console).ok();
        eprintln!("IOCS console: {} bytes written to iocs_console.bin", console.len());
    }
    if args.text {
        for (i, l) in render::scrape_text(&m.bus, 96, 32).iter().enumerate() {
            if !l.is_empty() {
                println!("{:2}|{}", i, l);
            }
        }
    }
    if let Some(prefix) = &args.lcd_png {
        use x68k_frontend::scale::{panel_row, View};
        let (w, h) = render::screen_size(&m.bus);
        let views = [("fit", View::Fit), ("crop", View::Crop { x: 0, y: h.saturating_sub(240) })];
        for (name, view) in views {
            let mut scratch = vec![0u16; 1024];
            let mut row = vec![0u16; 320];
            let mut g = FrameGrab { w: 0, h: 0, rgb: vec![] };
            g.begin_frame(320, 240);
            for y in 0..240 {
                panel_row(&m.bus, view, y, 240, &mut scratch, &mut row);
                g.line(y as u32, &row);
            }
            let path = format!("{}_{}.png", prefix, name);
            png::write_rgb(&path, 320, 240, &g.rgb).expect("png");
            eprintln!("wrote {} (320x240 panel, {:?} of {}x{})", path, view, w, h);
        }
    }
    if let Some(p) = &args.png {
        let mut g = FrameGrab { w: 0, h: 0, rgb: vec![] };
        x68k_core::host::present(&m, &mut g);
        png::write_rgb(p, g.w, g.h, &g.rgb).expect("png");
        eprintln!("wrote {} ({}x{})", p, g.w, g.h);
    }
    let video_wav = args.video.as_ref().map(|v| format!("{}.wav", v));
    for path in args.wav.iter().chain(&video_wav) {
        let n_frames = wav_samples.len() / 2;
        let data_bytes = (wav_samples.len() * 2) as u32;
        let mut buf = Vec::with_capacity(44 + data_bytes as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&2u16.to_le_bytes()); // stereo
        buf.extend_from_slice(&wav_rate.to_le_bytes());
        buf.extend_from_slice(&(wav_rate * 4).to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in &wav_samples {
            buf.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, &buf).expect("wav");
        let (mut peak_l, mut peak_r) = (0i32, 0i32);
        let mut sum_sq = 0f64;
        for ch in wav_samples.chunks_exact(2) {
            peak_l = peak_l.max((ch[0] as i32).abs());
            peak_r = peak_r.max((ch[1] as i32).abs());
            sum_sq += (ch[0] as f64) * (ch[0] as f64) + (ch[1] as f64) * (ch[1] as f64);
        }
        let rms = if wav_samples.is_empty() { 0.0 } else { (sum_sq / wav_samples.len() as f64).sqrt() };
        eprintln!(
            "wrote {} ({:.2} s, {} samples, peak L={} R={}, rms={:.1}, opm_keyons={}, adpcm_bytes={})",
            path,
            n_frames as f64 / wav_rate as f64,
            n_frames,
            peak_l,
            peak_r,
            rms,
            m.bus.opm.keyon_count,
            m.bus.adpcm.bytes_played
        );
    }
    if let (Some(v), Some(wav)) = (video, video_wav) {
        v.finish(&wav);
        std::fs::remove_file(wav).ok();
    }
}

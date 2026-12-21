//! SingleStepTests/m68000 runner.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Usage: cargo run --release -p m68k --example sst -- <path/to/m68000/v1> [filter] [-v N]
//!
//! Reads the `.json.bin` files directly (format from the repository's
//! decode.py). Each test is checked for the final register state and RAM
//! ("state") and separately for the cycle count ("cycles").

use m68k::{Bus, BusError, Cpu};
use std::collections::BTreeMap;

struct TestBus {
    mem: Vec<u8>,
    touched: Vec<u32>,
    writes: Vec<u32>,
}

impl Bus for TestBus {
    fn read_byte(&mut self, addr: u32) -> Result<u8, BusError> {
        Ok(self.mem[addr as usize])
    }
    fn read_word(&mut self, addr: u32) -> Result<u16, BusError> {
        let a = addr as usize;
        Ok(((self.mem[a] as u16) << 8) | self.mem[a + 1] as u16)
    }
    fn write_byte(&mut self, addr: u32, val: u8) -> Result<(), BusError> {
        self.mem[addr as usize] = val;
        self.writes.push(addr);
        Ok(())
    }
    fn write_word(&mut self, addr: u32, val: u16) -> Result<(), BusError> {
        let a = addr as usize;
        self.mem[a] = (val >> 8) as u8;
        self.mem[a + 1] = val as u8;
        self.writes.push(addr);
        self.writes.push(addr + 1);
        Ok(())
    }
}

#[derive(Clone, Default)]
struct State {
    regs: [u32; 19], // d0-d7 a0-a6 usp ssp sr pc
    prefetch: [u32; 2],
    ram: Vec<(u32, u8)>,
}

struct Test {
    name: String,
    initial: State,
    fin: State,
    length: u32,
    /// The transaction log contains an address-error cycle.
    address_error: bool,
}

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> Rd<'a> {
    fn u32(&mut self) -> u32 {
        let v = u32::from_le_bytes(self.b[self.p..self.p + 4].try_into().unwrap());
        self.p += 4;
        v
    }
    fn u16(&mut self) -> u16 {
        let v = u16::from_le_bytes(self.b[self.p..self.p + 2].try_into().unwrap());
        self.p += 2;
        v
    }
    fn u8(&mut self) -> u8 {
        let v = self.b[self.p];
        self.p += 1;
        v
    }
}

fn read_state(r: &mut Rd) -> State {
    let _n = r.u32();
    assert_eq!(r.u32(), 0x01234567);
    let mut st = State::default();
    for i in 0..19 {
        st.regs[i] = r.u32();
    }
    st.prefetch = [r.u32(), r.u32()];
    let n = r.u32();
    for _ in 0..n {
        let addr = r.u32();
        let data = r.u16();
        st.ram.push((addr, (data >> 8) as u8));
        st.ram.push((addr | 1, data as u8));
    }
    st
}

fn read_file(path: &std::path::Path) -> Vec<Test> {
    let b = std::fs::read(path).unwrap();
    let mut r = Rd { b: &b, p: 0 };
    assert_eq!(r.u32(), 0x1A3F5D71);
    let n = r.u32();
    let mut tests = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let _nb = r.u32();
        assert_eq!(r.u32(), 0xABC12367);
        let _nb = r.u32();
        assert_eq!(r.u32(), 0x89ABCDEF);
        let len = r.u32() as usize;
        let name = String::from_utf8_lossy(&r.b[r.p..r.p + len]).to_string();
        r.p += len;
        let initial = read_state(&mut r);
        let fin = read_state(&mut r);
        let _nb = r.u32();
        assert_eq!(r.u32(), 0x456789AB);
        let length = r.u32();
        let ntx = r.u32();
        let mut address_error = false;
        for _ in 0..ntx {
            let tw = r.u8();
            if tw == 4 || tw == 5 {
                address_error = true;
            }
            let _cyc = r.u32();
            if tw != 0 {
                for _ in 0..5 {
                    r.u32();
                }
            }
        }
        tests.push(Test { name, initial, fin, length, address_error });
    }
    tests
}

const NAMES: [&str; 19] = [
    "d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7", "a0", "a1", "a2", "a3", "a4", "a5", "a6", "usp", "ssp", "sr", "pc",
];

fn run_test(
    bus: &mut TestBus,
    t: &Test,
    ae_stats: &mut BTreeMap<String, BTreeMap<i64, u32>>,
    fname: &str,
) -> (Vec<String>, u32) {
    for &(a, v) in &t.initial.ram {
        bus.mem[a as usize] = v;
        bus.touched.push(a);
    }
    let mut cpu = Cpu::new();
    let i = &t.initial.regs;
    cpu.d.copy_from_slice(&i[0..8]);
    cpu.a[..7].copy_from_slice(&i[8..15]);
    // Enter with the right mode, then place the two stack pointers.
    cpu.set_sr(i[17] as u16);
    cpu.set_usp(i[15]);
    cpu.set_ssp(i[16]);
    cpu.pc = i[18].wrapping_sub(4);
    let start = cpu.cycles;
    cpu.execute_one(bus);
    let used = (cpu.cycles - start) as u32;

    let f = &t.fin.regs;
    let mut got = [0u32; 19];
    got[0..8].copy_from_slice(&cpu.d);
    got[8..15].copy_from_slice(&cpu.a[..7]);
    got[15] = cpu.usp();
    got[16] = cpu.ssp();
    got[17] = cpu.sr() as u32;
    // STOP leaves the prefetch queue as it is, so the test's "pc"
    // (next prefetch address) does not move past the immediate word.
    got[18] = if cpu.stopped { cpu.pc } else { cpu.pc.wrapping_add(4) };
    let mut errs = Vec::new();
    for k in 0..19 {
        if got[k] != f[k] {
            errs.push(format!("{} got {:08X} want {:08X}", NAMES[k], got[k], f[k]));
        }
    }
    let mut expected: BTreeMap<u32, u8> = BTreeMap::new();
    for &(a, v) in &t.fin.ram {
        expected.insert(a, v);
    }
    for (&a, &v) in &expected {
        let g = bus.mem[a as usize];
        if g != v {
            errs.push(format!("ram[{:06X}] got {:02X} want {:02X}", a, g, v));
        }
    }
    // Address error analysis: compare stacked PC.
    {
        let ssp = t.fin.regs[16];
        let rd = |m: &BTreeMap<u32, u8>, a: u32| m.get(&a).copied();
        let w = |o: u32| -> Option<u32> {
            Some(((rd(&expected, ssp + o)? as u32) << 8) | rd(&expected, ssp + o + 1)? as u32)
        };
        if let (Some(ir), Some(ph), Some(pl)) = (w(6), w(10), w(12)) {
            if ir == t.initial.prefetch[0] && got[16] == ssp && t.fin.regs[16] != t.initial.regs[16] {
                let exp_pc = (ph << 16) | pl;
                let gw = |o: u32| ((bus.mem[(ssp + o) as usize] as u32) << 8) | bus.mem[(ssp + o + 1) as usize] as u32;
                let got_pc = (gw(10) << 16) | gw(12);
                let ssw = w(0).unwrap_or(0);
                let mut name = t.name.splitn(2, ' ').nth(1).unwrap_or("").to_string();
                name = name.rsplitn(2, ' ').nth(1).unwrap_or(&name).to_string();
                let key = format!("{} | {} | {}", fname, name, if ssw & 0x10 != 0 { "R" } else { "W" });
                *ae_stats.entry(key).or_default().entry(exp_pc as i64 - got_pc as i64).or_default() += 1;
            }
        }
    }
    for &a in &bus.writes {
        if !expected.contains_key(&a) {
            errs.push(format!("unexpected write {:06X}", a));
        }
    }
    // Clean up.
    for &a in bus.touched.iter().chain(bus.writes.iter()) {
        bus.mem[a as usize] = 0;
    }
    bus.touched.clear();
    bus.writes.clear();
    (errs, used)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = args.get(1).expect("usage: sst <v1 dir> [filter] [-v N]");
    let filter = args.get(2).filter(|s| !s.starts_with('-')).cloned();
    let verbose: usize =
        args.iter().position(|a| a == "-v").and_then(|p| args.get(p + 1)).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".json.bin"))
        .collect();
    files.sort();
    let mut bus = TestBus { mem: vec![0; 1 << 24], touched: vec![], writes: vec![] };
    let (mut tot, mut tot_state, mut tot_cyc, mut tot_ae, mut tot_ae_ok, mut tot_ae_cyc) = (0, 0, 0, 0, 0, 0);
    let mut perfect = 0;
    let mut ae_stats: BTreeMap<String, BTreeMap<i64, u32>> = BTreeMap::new();
    let dump_ae = args.iter().any(|a| a == "-ae");
    for path in &files {
        let fname = path.file_name().unwrap().to_string_lossy().replace(".json.bin", "");
        if let Some(f) = &filter {
            if !fname.contains(f.as_str()) {
                continue;
            }
        }
        let tests = read_file(path);
        let (mut ok_state, mut ok_cyc, mut ae, mut ae_ok, mut ae_cyc) = (0, 0, 0, 0, 0);
        let mut shown = 0;
        for t in &tests {
            let is_ae = t.address_error;
            let (errs, used) = run_test(&mut bus, t, &mut ae_stats, &fname);
            if is_ae {
                ae += 1;
            }
            if errs.is_empty() {
                ok_state += 1;
                if is_ae {
                    ae_ok += 1;
                }
                if used == t.length {
                    ok_cyc += 1;
                    if is_ae {
                        ae_cyc += 1;
                    }
                } else if shown < verbose && !(is_ae && args.iter().any(|a| a == "-noae")) {
                    shown += 1;
                    println!("  [{}] {}: cycles got {} want {}", fname, t.name, used, t.length);
                }
            } else if shown < verbose {
                shown += 1;
                println!("  [{}] {}{}: {}", fname, t.name, if is_ae { " (AE)" } else { "" }, errs.join(", "));
            }
        }
        let n = tests.len();
        println!(
            "{:14} state {:5}/{:5}  cycles {:5}/{:5}  (address-error cases {:4}/{:4})",
            fname, ok_state, n, ok_cyc, n, ae_ok, ae
        );
        if ok_state == n && ok_cyc == n {
            perfect += 1;
        }
        tot += n;
        tot_state += ok_state;
        tot_cyc += ok_cyc;
        tot_ae += ae;
        tot_ae_ok += ae_ok;
        tot_ae_cyc += ae_cyc;
    }
    if dump_ae {
        for (k, v) in &ae_stats {
            println!("AE {} => {:?}", k, v);
        }
    }
    println!(
        "TOTAL: state {}/{} ({:.2}%), state+cycles {}/{} ({:.2}%), address-error cases {}/{} (cycles exact {}), non-AE state+cycles {}/{}, perfect files {}",
        tot_state,
        tot,
        100.0 * tot_state as f64 / tot.max(1) as f64,
        tot_cyc,
        tot,
        100.0 * tot_cyc as f64 / tot.max(1) as f64,
        tot_ae_ok,
        tot_ae,
        tot_ae_cyc,
        tot_cyc - tot_ae_cyc,
        tot - tot_ae,
        perfect
    );
}

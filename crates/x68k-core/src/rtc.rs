//! RP5C15 real-time clock.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! The clock counts emulated time (10,000,000 CPU cycles per second) from a
//! date given by the host at start-up. Registers are 4 bits wide; the year
//! register counts from 1980.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    /// 0 = Sunday.
    pub weekday: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl DateTime {
    pub const DEFAULT: DateTime = DateTime { year: 2026, month: 1, day: 1, weekday: 4, hour: 0, minute: 0, second: 0 };
}

fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

const CYCLES_PER_SEC: u64 = 10_000_000;

pub struct Rtc {
    t: DateTime,
    /// CPU cycle at which `t` was exact.
    base: u64,
    mode: u8,
    test: u8,
    bank1: [u8; 13],
    hour24: bool,
}

impl Rtc {
    pub fn new(start: DateTime) -> Self {
        Rtc { t: start, base: 0, mode: 0x08, test: 0, bank1: [0; 13], hour24: true }
    }

    pub fn now(&mut self, now: u64) -> DateTime {
        self.sync(now);
        self.t
    }

    fn sync(&mut self, now: u64) {
        if self.mode & 0x08 == 0 {
            // Timer stopped.
            self.base = now;
            return;
        }
        let secs = now.saturating_sub(self.base) / CYCLES_PER_SEC;
        if secs > 0 {
            self.base += secs * CYCLES_PER_SEC;
            self.add_seconds(secs);
        }
    }

    fn add_seconds(&mut self, mut secs: u64) {
        let t = &mut self.t;
        // Whole days first.
        let total = t.second as u64 + 60 * t.minute as u64 + 3600 * t.hour as u64 + secs;
        let days = total / 86400;
        secs = total % 86400;
        t.hour = (secs / 3600) as u8;
        t.minute = ((secs / 60) % 60) as u8;
        t.second = (secs % 60) as u8;
        for _ in 0..days.min(366 * 200) {
            t.weekday = (t.weekday + 1) % 7;
            t.day += 1;
            if t.day > days_in_month(t.year, t.month) {
                t.day = 1;
                t.month += 1;
                if t.month > 12 {
                    t.month = 1;
                    t.year += 1;
                }
            }
        }
    }

    pub fn read(&mut self, reg: u32, now: u64) -> u8 {
        self.sync(now);
        let t = self.t;
        let y = t.year.saturating_sub(1980) as u8;
        let v = match (self.mode & 1, reg) {
            (_, 13) => self.mode,
            (_, 14) => self.test,
            (_, 15) => 0,
            (0, 0) => t.second % 10,
            (0, 1) => t.second / 10,
            (0, 2) => t.minute % 10,
            (0, 3) => t.minute / 10,
            (0, 4) => {
                if self.hour24 {
                    t.hour % 10
                } else {
                    hour12(t.hour) % 10
                }
            }
            (0, 5) => {
                if self.hour24 {
                    t.hour / 10
                } else {
                    (hour12(t.hour) / 10) | if t.hour >= 12 { 2 } else { 0 }
                }
            }
            (0, 6) => t.weekday,
            (0, 7) => t.day % 10,
            (0, 8) => t.day / 10,
            (0, 9) => t.month % 10,
            (0, 10) => t.month / 10,
            (0, 11) => y % 10,
            (0, 12) => (y / 10) % 10,
            (_, 10) => self.hour24 as u8,
            (_, 11) => (t.year % 4) as u8,
            (_, r) => self.bank1[r as usize],
        };
        v & 0x0F
    }

    pub fn write(&mut self, reg: u32, v: u8, now: u64) {
        self.sync(now);
        let v = v & 0x0F;
        if reg == 13 {
            let was_running = self.mode & 0x08 != 0;
            self.mode = v;
            if !was_running {
                self.base = now;
            }
            return;
        }
        if reg == 14 {
            self.test = v;
            return;
        }
        if reg == 15 {
            return;
        }
        if self.mode & 1 == 1 {
            match reg {
                10 => self.hour24 = v & 1 != 0,
                11 => {}
                r => self.bank1[r as usize] = v,
            }
            return;
        }
        let t = &mut self.t;
        let set_lo = |x: u8, v: u8| (x / 10) * 10 + v.min(9);
        let set_hi = |x: u8, v: u8| v * 10 + x % 10;
        match reg {
            0 => t.second = set_lo(t.second, v),
            1 => t.second = set_hi(t.second, v.min(5)),
            2 => t.minute = set_lo(t.minute, v),
            3 => t.minute = set_hi(t.minute, v.min(5)),
            4 => t.hour = set_lo(t.hour, v),
            5 => t.hour = set_hi(t.hour, v & 3),
            6 => t.weekday = v % 7,
            7 => t.day = set_lo(t.day, v),
            8 => t.day = set_hi(t.day, v & 3),
            9 => t.month = set_lo(t.month, v),
            10 => t.month = set_hi(t.month, v & 1),
            11 => {
                let y = t.year.saturating_sub(1980) as u8;
                t.year = 1980 + set_lo(y, v) as u16;
            }
            12 => {
                let y = t.year.saturating_sub(1980) as u8;
                t.year = 1980 + set_hi(y, v) as u16;
            }
            _ => {}
        }
    }
}

fn hour12(h: u8) -> u8 {
    match h % 12 {
        0 => 12,
        x => x,
    }
}

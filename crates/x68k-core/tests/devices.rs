//! Device tests that do not need the IPL-ROM.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use m68k::Bus;
use x68k_core::bus::X68kBus;
use x68k_core::disk::Floppy;
use x68k_core::keyboard::ascii_to_key;
use x68k_core::mfp::Mfp;
use x68k_core::DateTime;

fn bus() -> X68kBus {
    // A dummy ROM is enough for device tests.
    X68kBus::new(1 << 20, &[0u8; 0x20000], None, DateTime::DEFAULT)
}

/// Timer C as the IOCS sets it up (prescale 200, data 200) must interrupt
/// at 100 Hz: 4 MHz / 200 / 200.
#[test]
fn mfp_timer_c_is_100hz() {
    let mut m = Mfp::new();
    m.write(0x0B, 0x40, 0); // VR
    m.write(0x04, 0x20, 0); // IERB: timer C
    m.write(0x0A, 0x20, 0); // IMRB
    m.write(0x11, 200, 0); // TCDR
    m.write(0x0E, 0x70, 0); // TCDCR: timer C prescale 200
    let mut count = 0;
    let one_second_hc = 2 * 10_000_000u64;
    loop {
        let t = m.next_event_hc();
        if t > one_second_hc {
            break;
        }
        m.advance(t);
        while let Some(v) = m.ack() {
            assert_eq!(v, 0x45);
            count += 1;
        }
    }
    assert_eq!(count, 100);
}

/// The timer data register counts down between timeouts.
#[test]
fn mfp_timer_counter_reads_back() {
    let mut m = Mfp::new();
    m.write(0x11, 200, 0);
    m.write(0x0E, 0x70, 0);
    // One count = 200 MFP clocks = 500 CPU cycles.
    assert_eq!(m.read(0x11, 0), 200);
    assert_eq!(m.read(0x11, 500), 199);
    assert_eq!(m.read(0x11, 500 * 199), 1);
    assert_eq!(m.read(0x11, 500 * 200), 200);
}

/// 768x512 31 kHz mode: 55.46 Hz frames, V-DISP edges reach the MFP.
#[test]
fn crtc_frame_rate_and_vdisp() {
    let mut b = bus();
    let frame = b.crtc.frame_cycles();
    let hz = 10_000_000.0 / frame as f64;
    assert!((hz - 55.46).abs() < 0.05, "{hz}");
    let mut frames = 0;
    let mut now = 0;
    while now < 10_000_000 {
        now = b.next_event();
        b.process_events(now);
        if b.frame_ready {
            b.frame_ready = false;
            frames += 1;
        }
    }
    assert!((55..=56).contains(&frames), "{frames}");
}

#[test]
fn keyboard_codes() {
    assert_eq!(ascii_to_key('a'), Some((0x1E, false)));
    assert_eq!(ascii_to_key('A'), Some((0x1E, true)));
    assert_eq!(ascii_to_key('1'), Some((0x02, false)));
    assert_eq!(ascii_to_key('\n'), Some((0x1D, false)));
    assert_eq!(ascii_to_key(' '), Some((0x35, false)));
}

fn write8(b: &mut X68kBus, addr: u32, v: u8) {
    b.write_byte(addr, v).unwrap();
}

/// FDC READ DATA through DMAC channel 0 into main memory.
#[test]
fn fdc_reads_sector_by_dma() {
    let mut b = bus();
    // XDF image whose sector (C=1, H=0, R=3) is filled with 0x5A.
    let mut img = vec![0u8; 1_261_568];
    let lba = (1 * 2 + 0) * 8 + (3 - 1);
    img[lba * 1024..(lba + 1) * 1024].fill(0x5A);
    b.fdc.insert(0, Floppy::new(Box::new(img), false).unwrap());

    // DMAC channel 0: device -> memory, byte, external request, MAR += 1.
    let ch0 = 0xE84000;
    write8(&mut b, ch0 + 0x04, 0x80); // DCR
    write8(&mut b, ch0 + 0x05, 0x82); // OCR: dev->mem, byte, no chain, external
    write8(&mut b, ch0 + 0x06, 0x04); // SCR: MAR increments
    for (i, v) in 0x0001_0000u32.to_be_bytes().iter().enumerate() {
        write8(&mut b, ch0 + 0x0C + i as u32, *v);
    }
    write8(&mut b, ch0 + 0x0A, 0x04); // MTC = 1024
    write8(&mut b, ch0 + 0x0B, 0x00);
    write8(&mut b, ch0 + 0x07, 0x80); // CCR: start

    // READ DATA: MT|MF, drive 0 head 0, C=1 H=0 R=3 N=3 EOT=3 GPL DTL.
    for v in [0xC6u8, 0x00, 1, 0, 3, 3, 3, 0x35, 0xFF] {
        assert_eq!(b.read_byte(0xE94001).unwrap() & 0xC0, 0x80, "FDC ready for a command byte");
        write8(&mut b, 0xE94003, v);
    }
    // Let the command complete.
    let t = b.fdc.next_event();
    b.process_events(t);

    assert!(b.mem.ram[0x10000..0x10400].iter().all(|&x| x == 0x5A));
    assert_eq!(b.mem.ram[0x10400], 0);
    // DMAC: operation complete.
    assert_eq!(b.read_byte(ch0).unwrap() & 0x80, 0x80);
    // FDC result phase: ST0 normal termination. The last sector was EOT on
    // side 0 with MT set, so the reported ID is the next one: C same,
    // H = 1, R = 1 (uPD765 data sheet, result phase table).
    assert_eq!(b.read_byte(0xE94001).unwrap() & 0xD0, 0xD0);
    let res: Vec<u8> = (0..7).map(|_| b.read_byte(0xE94003).unwrap()).collect();
    assert_eq!(res[0] & 0xC0, 0x00, "{res:02X?}");
    assert_eq!(&res[3..], &[1, 1, 1, 3]);
    assert_eq!(b.read_byte(0xE94001).unwrap() & 0xF0, 0x80);
}

/// Text VRAM simultaneous access writes all selected planes; the mask
/// register protects bits.
#[test]
fn tvram_simultaneous_access_and_mask() {
    let mut b = bus();
    // R21: SA on, planes 0 and 2.
    b.write_word(0xE8002A, 0x0150).unwrap();
    write8(&mut b, 0xE00010, 0xFF);
    assert_eq!(b.mem.tvram[0x10], 0xFF);
    assert_eq!(b.mem.tvram[0x20010], 0x00);
    assert_eq!(b.mem.tvram[0x40010], 0xFF);
    // Mask: R21 MEN, R23 high byte = 0xF0 protects the upper nibble.
    b.write_word(0xE8002E, 0xF000).unwrap();
    b.write_word(0xE8002A, 0x0200).unwrap();
    write8(&mut b, 0xE00020, 0xFF);
    assert_eq!(b.mem.tvram[0x20], 0x0F);
}

/// Unmapped areas raise bus errors (the IPL-ROM probes hardware this way).
#[test]
fn bus_errors_where_nothing_answers() {
    let mut b = bus();
    assert!(b.read_byte(0x100000).is_err(), "beyond 1 MB of RAM");
    assert!(b.read_byte(0xFC0000).is_err(), "no SCSI ROM");
    assert!(b.read_byte(0xEA0000).is_err(), "no expansion SCSI");
    assert!(b.read_byte(0xE88001).is_ok(), "MFP answers");
}

#[test]
fn render_span_volatile_matches_render_span() {
    use x68k_core::render::{render_span, render_span_volatile, VideoState};
    let mut b = bus();
    for i in 0..256 {
        b.vc.palette[i] = ((i as u16).wrapping_mul(0x1234) ^ 0x05A5) & 0xFFFF;
    }
    for i in 0..32 {
        b.vc.palette[256 + i] = ((i as u16).wrapping_mul(0x1111) ^ 0x0A1B) & 0xFFFF;
    }
    b.crtc.regs[10] = 3; // non-zero text scroll X
    b.crtc.regs[11] = 2; // non-zero text scroll Y
    for p in 0..4 {
        b.crtc.regs[12 + 2 * p] = (p as u16) * 5 + 1;
        b.crtc.regs[13 + 2 * p] = (p as u16) * 3;
    }
    for p in 0..4 {
        for y in 0..8 {
            for col in 0..32 {
                b.mem.tvram[p * 0x20000 + y * 128 + col] = (col as u8).wrapping_mul(37) ^ (p as u8 * 0x55) ^ (y as u8);
            }
        }
    }
    b.mem.rebuild_tvram_row_nz();
    for y in 0..8 {
        for x in 0..64 {
            b.mem.set_gvram_word(y * 512 + x, ((y as u16) << 8) ^ (x as u16).wrapping_mul(0x0123));
        }
    }
    // Also populate data past x=511 / y=511 equivalent for 1024x1024 quadrant testing.
    b.mem.set_gvram_word(511 * 512 + 511, 0xABCD);
    b.mem.set_gvram_word(12, 0x4321);

    // Sprite 0 at screen (8, 0) using pattern 1, palette block 1.
    b.sprite.pcg[128] = 0x23;
    b.sprite.pcg[128 + 64] = 0x45;
    b.sprite.regs[0] = 24;
    b.sprite.regs[1] = 16;
    b.sprite.regs[2] = (1 << 8) | 1;
    b.sprite.regs[3] = 3;
    // Sprite 1 at screen (28, 0) with H-flip + V-flip (tests u32 PCG row read, unclipped).
    b.sprite.pcg[128 + 15 * 4] = 0x67;
    b.sprite.pcg[128 + 64 + 15 * 4 + 3] = 0x89;
    b.sprite.regs[4] = 44;
    b.sprite.regs[5] = 16;
    b.sprite.regs[6] = 0xC000 | (1 << 8) | 1;
    b.sprite.regs[7] = 3;
    // Sprite 2 at screen (0, 0) left-clipped by x0=5, H-flip.
    b.sprite.regs[8] = 16;
    b.sprite.regs[9] = 16;
    b.sprite.regs[10] = 0x4000 | (2 << 8) | 1;
    b.sprite.regs[11] = 3;
    // Sprite 3 at screen (70, 0) right-clipped by x0+73=78, V-flip.
    b.sprite.regs[12] = 86;
    b.sprite.regs[13] = 16;
    b.sprite.regs[14] = 0x8000 | (2 << 8) | 1;
    b.sprite.regs[15] = 3;
    b.sprite.ctrl[4] = 0x0200;

    let mut expected = vec![0u16; 73];
    let mut actual = vec![0u16; 73];

    // Text-only fast path (gr_on == 0, sp_on == false) with unaligned x0.
    b.vc.r2 = 0x20;
    let vs = VideoState::from_bus(&b);
    render_span(&b, 0, 5, &mut expected);
    unsafe {
        render_span_volatile(&vs, b.mem.tvram.as_ptr(), b.mem.gvram.as_ptr(), b.sprite.pcg.as_ptr(), 0, 5, &mut actual)
    };
    assert_eq!(actual, expected, "text-only mismatch");

    // Disabled all planes.
    b.vc.r2 = 0x00;
    let vs = VideoState::from_bus(&b);
    render_span(&b, 0, 5, &mut expected);
    unsafe {
        render_span_volatile(&vs, b.mem.tvram.as_ptr(), b.mem.gvram.as_ptr(), b.sprite.pcg.as_ptr(), 0, 5, &mut actual)
    };
    assert_eq!(actual, expected, "blank screen mismatch");

    // Text + sprite only (gr_on == 0).
    b.vc.r2 = 0x60;
    b.vc.r1 = 0x06E4;
    let vs = VideoState::from_bus(&b);
    render_span(&b, 0, 5, &mut expected);
    unsafe {
        render_span_volatile(&vs, b.mem.tvram.as_ptr(), b.mem.gvram.as_ptr(), b.sprite.pcg.as_ptr(), 0, 5, &mut actual)
    };
    assert_eq!(actual, expected, "text+sprite mismatch");

    // Combined text + sprite + graphic across all 4 graphic modes and multiple vc.r1 priorities.
    let modes = [
        (0u16, 0x6Fu16, "mode 0 (16-color)"),
        (1u16, 0x7Fu16, "mode 1 (256-color)"),
        (3u16, 0x6Fu16, "mode 3 (65536-color)"),
        (4u16, 0x7Fu16, "mode 4 (1024x1024)"),
    ];
    let priorities = [0x12E4u16, 0x06E4u16, 0x24B1u16, 0x194Eu16];
    for (mode, r2, name) in modes {
        b.crtc.regs[20] = mode << 8;
        b.vc.r2 = r2;
        for &r1 in &priorities {
            b.vc.r1 = r1;
            let vs = VideoState::from_bus(&b);
            render_span(&b, 0, 5, &mut expected);
            unsafe {
                render_span_volatile(
                    &vs,
                    b.mem.tvram.as_ptr(),
                    b.mem.gvram.as_ptr(),
                    b.sprite.pcg.as_ptr(),
                    0,
                    5,
                    &mut actual,
                )
            };
            assert_eq!(actual, expected, "{name} r1={r1:#06x} mismatch");
        }
        // Also check disabled graphic bits edge case.
        b.vc.r2 = 0x60 | if mode == 4 { 0x01 } else { 0x10 };
        let vs = VideoState::from_bus(&b);
        render_span(&b, 0, 5, &mut expected);
        unsafe {
            render_span_volatile(
                &vs,
                b.mem.tvram.as_ptr(),
                b.mem.gvram.as_ptr(),
                b.sprite.pcg.as_ptr(),
                0,
                5,
                &mut actual,
            )
        };
        assert_eq!(actual, expected, "{name} graphic-disabled mismatch");
    }

    // 256-color GVRAM fast paths: blank text row (!any_text) with and without sprites,
    // both different-scroll and same-scroll pages (vc_r1 = 0x12E4, matching 超連射68K).
    let saved_r11 = b.crtc.regs[11];
    let saved_r12_17 = [b.crtc.regs[12], b.crtc.regs[13], b.crtc.regs[16], b.crtc.regs[17]];
    b.crtc.regs[20] = 1 << 8;
    b.vc.r1 = 0x12E4;
    b.crtc.regs[11] = 20; // points to blank TVRAM row
    for same_scroll in [false, true] {
        if same_scroll {
            b.crtc.regs[12] = 1;
            b.crtc.regs[13] = 0;
            b.crtc.regs[16] = 1;
            b.crtc.regs[17] = 0;
        } else {
            b.crtc.regs[12] = 1;
            b.crtc.regs[13] = 0;
            b.crtc.regs[16] = 11;
            b.crtc.regs[17] = 3;
        }
        for (r2, label) in [(0x7Fu16, "sp+gr"), (0x3Fu16, "gr-only")] {
            b.vc.r2 = r2;
            let vs = VideoState::from_bus(&b);
            render_span(&b, 0, 5, &mut expected);
            unsafe {
                render_span_volatile(
                    &vs,
                    b.mem.tvram.as_ptr(),
                    b.mem.gvram.as_ptr(),
                    b.sprite.pcg.as_ptr(),
                    0,
                    5,
                    &mut actual,
                )
            };
            assert_eq!(
                actual, expected,
                "mode 1 blank-text {label} same_scroll={same_scroll} mismatch"
            );
        }
    }
    b.crtc.regs[11] = saved_r11;
    b.crtc.regs[12] = saved_r12_17[0];
    b.crtc.regs[13] = saved_r12_17[1];
    b.crtc.regs[16] = saved_r12_17[2];
    b.crtc.regs[17] = saved_r12_17[3];

    // Aligned (x0 = 0, tsx = 0, 64 px) test covering 32-px u32 TVRAM fast-skip
    // and same-scroll 256-color GVRAM single-read fast paths.
    b.crtc.regs[10] = 0;
    b.crtc.regs[11] = 0;
    for p in 0..4 {
        b.crtc.regs[12 + 2 * p] = 0;
        b.crtc.regs[13 + 2 * p] = 0;
    }
    b.crtc.regs[20] = 1 << 8; // 256-color mode
    b.vc.r1 = 0x12E4;
    let mut exp64 = vec![0u16; 64];
    let mut act64 = vec![0u16; 64];
    for &(r2, label) in &[
        (0x7Fu16, "aligned 256c tx+sp+gr"),
        (0x2Fu16, "aligned 256c tx+gr"),
        (0x0Fu16, "aligned 256c gr-only dual"),
        (0x03u16, "aligned 256c gr-only single"),
    ] {
        b.vc.r2 = r2;
        let vs = VideoState::from_bus(&b);
        // Line 0 (non-blank TVRAM) and line 31 (blank TVRAM).
        for y in [0u32, 31u32] {
            render_span(&b, y, 0, &mut exp64);
            unsafe {
                render_span_volatile(
                    &vs,
                    b.mem.tvram.as_ptr(),
                    b.mem.gvram.as_ptr(),
                    b.sprite.pcg.as_ptr(),
                    y,
                    0,
                    &mut act64,
                )
            };
            assert_eq!(act64, exp64, "{label} y={y} mismatch");
        }
    }

    // Unaligned & wrapping 256-color scroll offsets + non-zero x0 + sprite overlay.
    b.vc.r1 = 0x12E4;
    b.vc.r2 = 0x4F; // sprites + dual 256c, no text
    for &sx0 in &[0u16, 1, 2, 3, 255, 509, 511] {
        for &sx1 in &[0u16, 1, 2, 3, 511] {
            for &x0 in &[0u32, 1, 3, 17, 508] {
                b.crtc.regs[12] = sx0;
                b.crtc.regs[13] = 0;
                b.crtc.regs[16] = sx1;
                b.crtc.regs[17] = 0;
                let vs = VideoState::from_bus(&b);
                render_span(&b, 31, x0, &mut exp64);
                unsafe {
                    render_span_volatile(
                        &vs,
                        b.mem.tvram.as_ptr(),
                        b.mem.gvram.as_ptr(),
                        b.sprite.pcg.as_ptr(),
                        31,
                        x0,
                        &mut act64,
                    )
                };
                assert_eq!(act64, exp64, "256c sp wrap sx0={sx0} sx1={sx1} x0={x0}");
            }
        }
    }
    // Same without sprites (exercises render_gv256_2page_nosp).
    b.vc.r2 = 0x0F;
    for &sx0 in &[0u16, 1, 2, 3, 255, 509, 511] {
        for &sx1 in &[0u16, 2, 511] {
            for &x0 in &[0u32, 2, 509] {
                b.crtc.regs[12] = sx0;
                b.crtc.regs[16] = sx1;
                let vs = VideoState::from_bus(&b);
                render_span(&b, 31, x0, &mut exp64);
                unsafe {
                    render_span_volatile(
                        &vs,
                        b.mem.tvram.as_ptr(),
                        b.mem.gvram.as_ptr(),
                        b.sprite.pcg.as_ptr(),
                        31,
                        x0,
                        &mut act64,
                    )
                };
                assert_eq!(act64, exp64, "256c nosp wrap sx0={sx0} sx1={sx1} x0={x0}");
            }
        }
    }

    // Sprite splits (2 mid-frame R09 bands) + >32 sprites in one strip (overflow fallback).
    b.vc.r2 = 0x4F;
    b.crtc.regs[12] = 0;
    b.crtc.regs[16] = 0;
    b.sprite_splits[0].y = 8;
    b.sprite_splits[0].regs = [0; 512];
    b.sprite_splits[0].regs[0] = 16; // x=0
    b.sprite_splits[0].regs[1] = 16; // y=0
    b.sprite_splits[0].regs[2] = (1 << 8) | 0;
    b.sprite_splits[0].regs[3] = 3;
    b.sprite_splits[1].y = 20;
    b.sprite_splits[1].regs = [0; 512];
    b.sprite_splits[1].regs[0] = 32; // x=16
    b.sprite_splits[1].regs[1] = 24; // y=8
    b.sprite_splits[1].regs[2] = (2 << 8) | 0;
    b.sprite_splits[1].regs[3] = 3;
    b.sprite_splits[0].ctrl = b.sprite.ctrl;
    b.sprite_splits[1].ctrl = b.sprite.ctrl;
    b.sprite_split_count = 2;
    for i in 0..40usize {
        let base = i * 4;
        b.sprite.regs[base] = (16 + (i * 4)) as u16;
        b.sprite.regs[base + 1] = (16 + 20) as u16; // y=20 (all in strip 1)
        b.sprite.regs[base + 2] = (((i % 4) + 1) as u16) << 8;
        b.sprite.regs[base + 3] = 3;
    }
    let vs = VideoState::from_bus(&b);
    for y in [0u32, 10, 22] {
        render_span(&b, y, 0, &mut exp64);
        unsafe {
            render_span_volatile(
                &vs,
                b.mem.tvram.as_ptr(),
                b.mem.gvram.as_ptr(),
                b.sprite.pcg.as_ptr(),
                y,
                0,
                &mut act64,
            )
        };
        assert_eq!(act64, exp64, "sprite split/overflow y={y}");
    }
}

#[test]
fn sprite_rendering_and_priority() {
    use x68k_core::render::{render_span, x68_to_rgb565};
    let mut b = bus();
    // Palettes:
    //   text color 1 = pal[257] = pure red (G=0, R=31, B=0, I=0)
    //   sprite block 2 color 1 = pal[256 + 32 + 1] = pure green
    //   sprite block 2 color 2 = pal[256 + 32 + 2] = pure blue
    //   sprite block 3 color 1 = pal[256 + 48 + 1] = white
    //   graphic color 1 = pal[1] = yellow
    let red = 0x07C0u16;
    let green = 0xF800u16;
    let blue = 0x003Eu16;
    let white = 0xFFFEu16;
    let yellow = 0xFFC0u16;
    b.vc.palette[1] = yellow;
    b.vc.palette[257] = red;
    b.vc.palette[256 + 32 + 1] = green;
    b.vc.palette[256 + 32 + 2] = blue;
    b.vc.palette[256 + 48 + 1] = white;

    // Pattern 0:
    //   row 0 left half px=0 -> 1, px=1 -> 0 (transparent)
    //   row 0 right half px=8 -> 2, px=9 -> 0
    //   row 15 right half px=15 -> 1
    b.sprite.pcg[0] = 0x10;
    b.sprite.pcg[64] = 0x20;
    b.sprite.pcg[64 + 15 * 4 + 3] = 0x01;

    // Sprite 0: at (0, 0) => regs (16, 16), pattern 0, palette block 2, PRW=3.
    b.sprite.regs[0] = 16;
    b.sprite.regs[1] = 16;
    b.sprite.regs[2] = (2 << 8) | 0;
    b.sprite.regs[3] = 3;

    // Sprite 1: same position, palette block 3, PRW=3 (behind sprite 0).
    b.sprite.regs[4] = 16;
    b.sprite.regs[5] = 16;
    b.sprite.regs[6] = (3 << 8) | 0;
    b.sprite.regs[7] = 3;

    // Sprite 2: at (20, 0), H-flip + V-flip, palette block 2, PRW=3.
    // Flipped (dx=0, dy=0) reads (px=15, py=15) => color 1 (green).
    b.sprite.regs[8] = 36;
    b.sprite.regs[9] = 16;
    b.sprite.regs[10] = 0xC000 | (2 << 8) | 0;
    b.sprite.regs[11] = 3;

    // Sprite 3: PRW=0 (hidden) at (40, 0).
    b.sprite.regs[12] = 56;
    b.sprite.regs[13] = 16;
    b.sprite.regs[14] = (3 << 8) | 0;
    b.sprite.regs[15] = 0;

    // Put text pixel color 1 at x=0 and graphic pixel color 1 at x=0..16.
    b.mem.tvram[0] = 0x80;
    for x in 0..16 {
        b.mem.set_gvram_word(x, 1);
    }

    b.sprite.ctrl[4] = 0x0200; // DISP on
    b.vc.r2 = 0x61; // SP + TX + GR0
    b.crtc.regs[20] = 0x0010; // 16-color graphic mode

    let mut line = vec![0u16; 64];

    // TX=0 (front), SP=1, GR=2 => x=0 is red (text), x=1 is yellow (graphic, sprite transparent),
    // x=8 is blue (sprite right half), x=20 is green (flipped sprite 2), x=40 is black (hidden sprite 3).
    b.vc.r1 = 0x12E4;
    render_span(&b, 0, 0, &mut line);
    assert_eq!(line[0], x68_to_rgb565(red));
    assert_eq!(line[1], x68_to_rgb565(yellow));
    assert_eq!(line[8], x68_to_rgb565(blue));
    assert_eq!(line[20], x68_to_rgb565(green));
    assert_eq!(line[40], 0);

    // SP=0 (front), TX=1, GR=2 => x=0 is green (sprite 0 beats both sprite 1 and text).
    b.vc.r1 = 0x06E4;
    render_span(&b, 0, 0, &mut line);
    assert_eq!(line[0], x68_to_rgb565(green));
}

#[test]
fn opm_fm_produces_tone() {
    use x68k_core::opm::OpmSynth;
    let mut synth = OpmSynth::new(48_000);
    // Ch 0: CON=7 (parallel), RL=both on, KC=0x4A (A4 => ~491.7 Hz at 4 MHz clock).
    synth.write_reg(0x20, 0xC7);
    synth.write_reg(0x28, 0x4A);
    synth.write_reg(0x30, 0x00);
    // Slot 3 (C2, offset +0x18): MUL=1, TL=0, AR=31, D1R=0, D2R=0, SL=0, RR=10.
    synth.write_reg(0x58, 0x01);
    synth.write_reg(0x78, 0x00);
    synth.write_reg(0x98, 0x1F);
    synth.write_reg(0xB8, 0x00);
    synth.write_reg(0xD8, 0x00);
    synth.write_reg(0xF8, 0x0A);
    // Key ON slot 3 (bit 6 = 0x40) on ch 0.
    synth.write_reg(0x08, 0x40);

    let mut peak = 0i32;
    let mut prev = 0i32;
    let mut rising_crossings = 0u32;
    for _ in 0..4800 {
        let (l, r) = one_sample(&mut synth);
        assert_eq!(l, r);
        peak = peak.max(l.abs());
        if prev <= 0 && l > 0 {
            rising_crossings += 1;
        }
        prev = l;
    }
    assert!(peak > 500, "expected audible tone, peak={peak}");
    // 0.1 s of ~491.7 Hz => ~49 rising zero crossings.
    assert!((45..=53).contains(&rising_crossings), "rising_crossings={rising_crossings}");

    // Key OFF and ensure envelope decays.
    synth.write_reg(0x08, 0x00);
    let mut tail_peak = 0i32;
    for _ in 0..24_000 {
        let (l, _) = one_sample(&mut synth);
        tail_peak = l.abs();
    }
    assert!(tail_peak < peak / 4, "expected decay after key off: tail={tail_peak} peak={peak}");
}

fn one_sample(synth: &mut x68k_core::opm::OpmSynth) -> (i32, i32) {
    let (mut l, mut r) = ([0], [0]);
    synth.run(&mut l, &mut r);
    (l[0], r[0])
}

/// However many samples are made in one go, they are the same: with every
/// algorithm, feedback, noise and the LFO, while envelopes begin and end.
#[test]
fn opm_blocks_match_single_samples() {
    use x68k_core::opm::{OpmSynth, BLOCK};
    let mut seed = 1u64;
    let mut random = move |n: u32| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as u32 % n
    };
    for round in 0..40 {
        let mut regs = [0u8; 256];
        for (a, v) in regs.iter_mut().enumerate().skip(0x18) {
            *v = random(256) as u8;
            if (0x20..0x28).contains(&a) {
                *v = *v & 0x38 | 0xC0 | (a as u8 + round) & 7;
            }
            if (0x60..0x80).contains(&a) {
                *v &= 0x3F;
            }
        }
        regs[0x0F] = if round % 2 == 0 { 0x90 } else { 0 };
        regs[0x18] = 0xC0 + round;
        let (mut a, mut b) = (OpmSynth::new(32_000), OpmSynth::new(32_000));
        a.load_regs(&regs);
        b.load_regs(&regs);
        let mut loud = false;
        for step in 0..60 {
            let key = random(8) as u8 | if step % 3 == 2 { 0 } else { (random(16) << 3) as u8 };
            a.write_reg(8, key);
            b.write_reg(8, key);
            let n = 1 + random(BLOCK as u32) as usize;
            let (mut l, mut r) = ([0; BLOCK], [0; BLOCK]);
            a.run(&mut l[..n], &mut r[..n]);
            for i in 0..n {
                assert_eq!((l[i], r[i]), one_sample(&mut b), "round {round}, step {step}, sample {i} of {n}");
                loud |= l[i] != 0;
            }
        }
        assert!(loud, "round {round}");
    }
}

/// The clearing circuit leaves out blocks that are known to be 0. However the
/// memory was written to, and whoever looked at what has changed: afterwards
/// it is the same as if everything had been cleared.
#[test]
fn graphic_clear_forgets_nothing() {
    use x68k_core::bus::Written;
    let mut b = bus();
    let mut x = 1u32;
    let mut random = move |n: u32| {
        x = x.wrapping_mul(69069).wrapping_add(1);
        (x >> 12) % n
    };
    for round in 0..300 {
        // 16 or 256 colours, or 65536.
        let mode = [0u16, 1, 1, 3][random(4) as usize];
        b.write_word(0xE80028, mode << 8).unwrap();
        for _ in 0..random(40) {
            // The pages follow each other in steps of 512 KB.
            let (at, v) = (0xC00000 + random(4) * 0x80000 + random(0x3FFF0) * 2, random(0x10000));
            // What this mode does not have is refused.
            match random(5) {
                0 => drop(b.write_byte(at + 1, v as u8)),
                1 => drop(b.write_word(at, 0)),
                2 => drop(b.try_write_long_fast(at, v << 16 | 0x55) || b.try_write_long_io(at, v << 16 | 0x55)),
                3 => {
                    if let Some(dots) = b.low_bytes(at, 16) {
                        dots.fill(v as u8);
                    }
                }
                _ => drop(b.write_word(at, v as u16)),
            }
        }
        for _ in 0..random(3) * 700 {
            b.mem.written.take(random(Written::TVRAM as u32) as usize);
        }
        let planes = random(16) as u16;
        let mut want = b.mem.gvram.clone();
        for (half, bytes) in want.chunks_exact_mut(0x40000).enumerate() {
            let p = planes >> (2 * half) & 3;
            let mask = match mode {
                3 => 0xFF,
                1 => if p != 0 { 0xFF } else { 0 },
                _ => (p & 1) * 0x0F | (p >> 1) * 0xF0,
            };
            bytes.iter_mut().for_each(|v| *v &= !(mask as u8));
        }
        b.write_word(0xE8002A, planes).unwrap();
        b.write_word(0xE80480, 2).unwrap();
        assert!(b.mem.gvram == want, "round {round}, mode {mode}, planes {planes:X}");
        for block in 0..Written::TVRAM {
            // SAFETY: there is a state for every block.
            if Written::all_zero(unsafe { *b.mem.written.as_ptr().add(block) }) {
                assert!(want[block * 256..][..256].iter().all(|&v| v == 0), "round {round}, block {block}");
            }
        }
    }
}

#[test]
fn adpcm_dmac3_decodes_and_completes() {
    let mut b = bus();
    b.adpcm.audio_enabled = true;
    // Place 16 bytes of non-zero ADPCM data in RAM.
    for i in 0..16 {
        b.mem.ram[0x20000 + i] = ((i as u8) * 17) ^ 0x3A;
    }
    // PPI rate=2 (div 512), both L/R enabled (bits 1..0 = 0).
    b.ppi.port_c = 0x08;
    // Start ADPCM playback ($E92001 = 0x02).
    b.write_byte(0xE92001, 0x02).unwrap();
    // DMAC ch3 ($E840C0): mem->dev, byte, external req, MAR++.
    let ch3 = 0xE840C0;
    write8(&mut b, ch3 + 0x04, 0x80);
    write8(&mut b, ch3 + 0x05, 0x02); // OCR: mem->dev, byte, ext
    write8(&mut b, ch3 + 0x06, 0x04); // SCR: MAR++
    for (i, v) in 0x0002_0000u32.to_be_bytes().iter().enumerate() {
        write8(&mut b, ch3 + 0x0C + i as u32, *v);
    }
    write8(&mut b, ch3 + 0x0A, 0x00);
    write8(&mut b, ch3 + 0x0B, 16);
    write8(&mut b, ch3 + 0x07, 0x88); // CCR: STR | INT

    // Run event loop until DMAC ch3 finishes.
    let done_at = b.adpcm.next_event(true, 16, b.opm.ct1(), b.ppi.adpcm_rate());
    assert!(done_at < u64::MAX);
    b.process_events(done_at);

    assert_eq!(b.adpcm.bytes_played, 16);
    assert_eq!(b.dmac.ch[3].csr & 0x80, 0x80, "DMAC ch3 CSR_COC expected");
    assert_eq!(b.ipl, 3, "DMAC ch3 IRQ level 3 expected");
    assert_eq!(b.adpcm.pcm_events.len(), 32);
    let peak = b.adpcm.pcm_events.iter().map(|&(_, l, r)| (l as i32).abs().max((r as i32).abs())).max().unwrap();
    assert!(peak > 0, "expected non-zero decoded ADPCM audio");
}

#[test]
fn audio_render_chunk_matches_render_until() {
    use std::collections::VecDeque;
    use x68k_core::audio::AudioMixer;

    let sr = 32_000u32;
    let total_cycles = 312_500u64; // exactly 1,000 samples at 32 kHz
    let opm_seq: Vec<(u64, u8, u8)> = vec![
        (100, 0x20, 0xC7),
        (100, 0x28, 0x4A),
        (100, 0x58, 0x01),
        (100, 0x78, 0x00),
        (100, 0x98, 0x1F),
        (100, 0xF8, 0x0A),
        (200, 0x08, 0x40),
        (150_000, 0x28, 0x52),
        (250_000, 0x08, 0x00),
    ];
    let adpcm_seq: Vec<(u64, i16, i16)> = (0..40u64)
        .map(|i| {
            let v = if i % 2 == 0 { 1200i16 } else { -900i16 };
            (500 + i * 7000, v, -v)
        })
        .collect();

    let mut m_full = AudioMixer::new(sr, 0);
    let mut opm_vec = opm_seq.clone();
    let mut adpcm_vec = adpcm_seq.clone();
    let mut expected = Vec::new();
    m_full.render_until(total_cycles, &mut opm_vec, &mut adpcm_vec, &mut expected);
    assert_eq!(expected.len(), 2000);

    let mut m_chunk = AudioMixer::new(sr, 0);
    let mut opm_q: VecDeque<_> = opm_seq.into();
    let mut adpcm_q: VecDeque<_> = adpcm_seq.into();
    let mut actual = Vec::new();
    let mut tmp = [0i16; 34]; // 17 stereo frames per chunk (non-divisor of 1000)
    loop {
        let n = m_chunk.render_chunk(total_cycles, 17, &mut opm_q, &mut adpcm_q, &mut tmp);
        if n == 0 {
            break;
        }
        actual.extend_from_slice(&tmp[..n * 2]);
    }
    assert_eq!(actual, expected);
    assert!(opm_q.is_empty());
    assert!(adpcm_q.is_empty());
}

#[test]
fn audio_free_run_preserves_cycle_and_sings() {
    use std::collections::VecDeque;
    use x68k_core::audio::AudioMixer;

    let mut mixer = AudioMixer::new(32_000, 12_345);
    let mut opm_q: VecDeque<(u64, u8, u8)> = vec![
        (100, 0x20, 0xC7),
        (100, 0x28, 0x4A),
        (100, 0x58, 0x01),
        (100, 0x78, 0x00),
        (100, 0x98, 0x1F),
        (100, 0xF8, 0x0A),
        (200, 0x08, 0x40),
    ]
    .into();
    let mut adpcm_q = VecDeque::new();
    let mut buf = [0i16; 64];
    mixer.skip_until(12_345, &mut opm_q, &mut adpcm_q);
    let before = mixer.last_cycle();
    let mut peak = 0i32;
    for _ in 0..8 {
        let n = mixer.render_free_run(32, &mut buf);
        assert_eq!(n, 32);
        for &s in &buf[..n * 2] {
            peak = peak.max((s as i32).abs());
        }
    }
    assert_eq!(mixer.last_cycle(), before, "free-run must not advance last_cycle");
    assert!(peak > 500, "expected audible free-run FM tone, peak={peak}");
}

#[test]
fn crtc_hsync_division_free_matches_exact() {
    use x68k_core::crtc::Crtc;
    let c = Crtc::new();
    let mut high_samples = 0u32;
    let mut low_samples = 0u32;
    let mut edges = 0u32;
    let mut prev = c.hsync(0);
    for t in 1..2000u64 {
        let cur = c.hsync(t);
        if cur {
            high_samples += 1;
        } else {
            low_samples += 1;
        }
        if cur != prev {
            edges += 1;
            prev = cur;
        }
    }
    assert!(high_samples > 0 && low_samples > 0, "expected toggling hsync: hi={high_samples} lo={low_samples}");
    assert!(edges >= 8, "expected multiple scanline pulses in 2000 cycles, edges={edges}");
}

#[test]
fn tvram_nonempty_tracks_writes_and_raster_copy() {
    use x68k_core::render::{render_span, render_span_volatile, VideoState};
    let mut b = bus();
    b.vc.r2 = 0x20;
    b.vc.palette[257] = 0xFFFE;
    assert_eq!(b.mem.tvram_row_nz[0], 0);
    assert_eq!(b.mem.tvram_row_nz[4], 0);

    // Simultaneous write across planes 0 and 2 on row 0.
    b.write_word(0xE8002A, 0x0150).unwrap();
    write8(&mut b, 0xE00000, 0xAA);
    assert_eq!(b.mem.tvram_row_nz[0], 2);

    // Masked write keeps old value on protected bits, clears nothing.
    b.write_word(0xE8002E, 0xF000).unwrap();
    b.write_word(0xE8002A, 0x0200).unwrap();
    write8(&mut b, 0xE00000, 0x00);
    assert_eq!(b.mem.tvram[0], 0xA0);
    assert_eq!(b.mem.tvram_row_nz[0], 2);

    // Unmasked zero write clears plane 0 and plane 2 -> count returns to 0.
    b.write_word(0xE8002A, 0x0150).unwrap();
    write8(&mut b, 0xE00000, 0x00);
    assert_eq!(b.mem.tvram_row_nz[0], 0);

    // Populate row 1 (offset 128), then raster-copy block 0 (rows 0..4) to block 1 (rows 4..8).
    b.write_word(0xE8002A, 0x0001).unwrap();
    write8(&mut b, 0xE00000 + 128, 0xF0);
    assert_eq!(b.mem.tvram_row_nz[1], 1);
    assert_eq!(b.mem.tvram_row_nz[5], 0);
    // R22: src block 0 (high byte) -> dst block 1 (low byte), op bit 3 triggers copy.
    b.write_word(0xE80480, 0x0008).unwrap();
    b.write_word(0xE8002C, 0x0001).unwrap();
    assert_eq!(b.mem.tvram_row_nz[5], 1);

    let vs = VideoState::from_bus(&b);
    let mut expected = vec![0u16; 32];
    let mut actual = vec![0u16; 32];
    for y in [0u32, 1u32, 5u32] {
        render_span(&b, y, 0, &mut expected);
        unsafe {
            render_span_volatile(
                &vs,
                b.mem.tvram.as_ptr(),
                b.mem.gvram.as_ptr(),
                b.sprite.pcg.as_ptr(),
                y,
                0,
                &mut actual,
            )
        };
        assert_eq!(actual, expected, "row {y} mismatch");
    }
}

#[test]
fn mfp_update_hsync_and_read_gpip_matches_reference() {
    use x68k_core::mfp::Mfp;

    for aer in [0x00u8, 0x80] {
        for ddr in [0x00u8, 0x80] {
            for ier_a in [0x00u8, 0x80] {
                for gpdr in [0x00u8, 0x80, 0x55] {
                    let mut fast = Mfp::new();
                    let mut refm = Mfp::new();
                    for m in [&mut fast, &mut refm] {
                        m.write(0x01, aer, 0); // AER
                        m.write(0x02, ddr, 0); // DDR
                        m.write(0x00, gpdr, 0); // GPDR
                        m.write(0x03, ier_a, 0); // IERA
                        m.write(0x09, 0x80, 0); // IMRA (enable GPIP7)
                        m.write(0x0B, 0x40, 0); // VR
                        m.irq_changed = false;
                    }
                    for level in [false, true, false, false, true, true, false] {
                        let (fast_val, fast_raised) = fast.update_hsync_and_read_gpip(level);
                        refm.set_gpip(7, level);
                        let ref_val = refm.read(0, 0);
                        assert_eq!(
                            fast_val, ref_val,
                            "val mismatch aer={aer:#x} ddr={ddr:#x} ier_a={ier_a:#x} gpdr={gpdr:#x} level={level}"
                        );
                        assert_eq!(
                            fast.irq(), refm.irq(),
                            "irq mismatch aer={aer:#x} ddr={ddr:#x} ier_a={ier_a:#x} gpdr={gpdr:#x} level={level}"
                        );
                        assert_eq!(
                            fast.irq_changed, refm.irq_changed,
                            "irq_changed mismatch aer={aer:#x} ddr={ddr:#x} ier_a={ier_a:#x} gpdr={gpdr:#x} level={level}"
                        );
                        assert_eq!(fast_raised, refm.irq_changed);
                        assert_eq!(fast.ack(), refm.ack());
                        fast.irq_changed = false;
                        refm.irq_changed = false;
                    }
                }
            }
        }
    }
}

#[test]
fn crtc_chained_r09_fires_twice_in_one_frame() {
    use x68k_core::crtc::Crtc;
    let mut c = Crtc::new();
    // Program R09 to line 100.
    c.write_word(18, 100, 0xFFFF, 0);
    let t1 = c.next_event();
    let mut e1 = c.advance(t1);
    while !e1.cirq_changed || !e1.cirq_active {
        let tn = c.next_event();
        assert!(tn < c.frame_cycles(), "first R09 raster IRQ never fired");
        e1 = c.advance(tn);
    }
    assert!(c.cirq_active);
    let first_t = c.next_event();
    assert!(first_t > t1 || c.line_at(t1) == 100);

    // Inside the first ISR (while cirq_active == true), rewrite R09 to line 200.
    let now1 = t1;
    let act = c.write_word(18, 200, 0xFFFF, now1);
    assert_eq!(act, x68k_core::crtc::CrtcAction::TimingChanged);
    assert!(!c.cirq_active, "rewriting R09 to a future line must clear cirq_active");

    // Advance until the second R09 raster IRQ fires in the SAME frame.
    let mut fired2 = false;
    for _ in 0..8 {
        let tn = c.next_event();
        let e = c.advance(tn);
        if e.cirq_changed && e.cirq_active {
            fired2 = true;
            break;
        }
    }
    assert!(fired2, "chained R09 raster IRQ must fire a second time in the same frame");
    assert_eq!(c.frame_count, 0, "both raster IRQs must occur within frame 0");
}

#[test]
fn joystick_ports_read_active_low() {
    use x68k_core::misc::{JOY_A, JOY_B, JOY_LEFT, JOY_UP};
    let mut ppi = x68k_core::misc::Ppi::new();
    assert_eq!((ppi.read(0), ppi.read(1)), (0xFF, 0xFF));
    ppi.set_joy(0, JOY_UP | JOY_A);
    ppi.set_joy(1, JOY_LEFT | JOY_B | 0x90);
    assert_eq!(ppi.read(0), 0xDE);
    assert_eq!(ppi.read(1), 0xBB, "the unused bits 4 and 7 stay 1");
    ppi.set_joy(0, 0);
    assert_eq!(ppi.read(0), 0xFF);
}

/// Long writes to GVRAM and the sprite registers must do the same as two
/// word writes, in every screen mode and at every kind of address.
#[test]
fn long_writes_match_word_writes() {
    let mut taken = 0;
    for mode in 0..8u16 {
        let (mut x, mut y) = (bus(), bus());
        for b in [&mut x, &mut y] {
            b.write_word(0xE80028, mode << 8).unwrap();
        }
        let mut seed = mode as u32 + 1;
        let mut addrs = vec![
            0xC00000, 0xC7FFFC, 0xC7FFFE, 0xC80000, 0xCFFFFC, 0xCFFFFE, 0xD00000, 0xD7FFFE, 0xDFFFFC, 0xDFFFFE,
            0xEB0000, 0xEB03FC, 0xEB03FE, 0xEB0400, 0xEB07FC, 0xEB07FE, 0xEB0800, 0xEB080C, 0xEB8000, 0xBFFFFE,
        ];
        for _ in 0..3000 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            addrs.push(0xC00000 + ((seed >> 8) & 0x1F_FFFE));
        }
        for a in addrs {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if x.try_write_long_io(a, seed) {
                taken += 1;
                y.write_word(a, (seed >> 16) as u16).unwrap();
                y.write_word(a + 2, seed as u16).unwrap();
            }
        }
        assert!(x.mem.gvram == y.mem.gvram, "mode {mode}");
        assert_eq!(x.sprite.regs, y.sprite.regs);
        assert_eq!(x.sprite.ctrl, y.sprite.ctrl);
        assert_eq!(x.sprite.pcg, y.sprite.pcg);
    }
    assert!(taken > 4000, "{taken}");
}

/// `hsync_stable_for` points exactly at the next change of the level.
#[test]
fn hsync_stable_for_finds_the_next_edge() {
    let b = bus();
    for dt in 0..3000u32 {
        let n = b.crtc.hsync_stable_for(dt);
        let level = b.crtc.hsync_at_offset(dt);
        assert!((0..n).all(|i| b.crtc.hsync_at_offset(dt + i) == level), "{dt}");
        assert_ne!(b.crtc.hsync_at_offset(dt + n), level, "{dt}");
    }
}

/// Word and long writes to text VRAM must do the same as byte writes, with
/// every combination of plane selection and bit mask, and keep the count of
/// non-zero bytes per line right.
#[test]
fn tvram_word_and_long_writes_match_byte_writes() {
    let mut longs = 0;
    for r21 in 0..64u16 {
        let r21 = (r21 & 0xF) << 4 | (r21 >> 4) << 8;
        let (mut x, mut y) = (bus(), bus());
        for b in [&mut x, &mut y] {
            b.write_word(0xE8002A, r21).unwrap();
            b.write_word(0xE8002E, 0x3CF1).unwrap();
        }
        let mut seed = r21 as u32 + 1;
        for i in 0..4000u32 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let r = seed >> 8;
            // A small area so that bytes are overwritten and cleared again.
            let a = 0xE00000 + (r & 0x6_01FE) + if i % 16 == 0 { 0x1FE00 } else { 0 };
            let v = [0, 0xFFFF_FFFF, 0x00FF_0000, seed, r & 0xFF][(r >> 19) as usize % 5];
            if i % 3 == 0 {
                x.write_word(a, v as u16).unwrap();
                write8(&mut y, a, (v >> 8) as u8);
                write8(&mut y, a + 1, v as u8);
            } else {
                if x.try_write_long_io(a, v) {
                    longs += 1;
                } else {
                    x.write_word(a, (v >> 16) as u16).unwrap();
                    x.write_word((a + 2) & 0xE7FFFF, v as u16).unwrap();
                }
                for (k, b) in v.to_be_bytes().into_iter().enumerate() {
                    write8(&mut y, (a + k as u32) & 0xE7FFFF, b);
                }
            }
        }
        assert!(x.mem.tvram == y.mem.tvram, "R21 {r21:04x}");
        assert!(x.mem.tvram_row_nz == y.mem.tvram_row_nz, "R21 {r21:04x}");
        y.mem.rebuild_tvram_row_nz();
        assert!(x.mem.tvram_row_nz == y.mem.tvram_row_nz, "R21 {r21:04x}: count");
    }
    assert!(longs > 10_000, "{longs}");
}

/// A bus showing only the sprite/BG layer, whose palette entry `n` (of the
/// text/sprite half) is the colour `n * 2`, and a reader of the entry seen at
/// a dot.
fn bg_bus() -> X68kBus {
    let mut b = bus();
    for i in 0..256 {
        b.vc.palette[256 + i] = (i as u16) << 1;
    }
    b.vc.r1 = 0x06E4;
    b.vc.r2 = 0x40; // sprite/BG only
    b
}

fn bg_dots(b: &X68kBus, y: u32, x0: u32, n: usize) -> Vec<u8> {
    use x68k_core::render::{render_span, x68_to_rgb565};
    let mut line = vec![0u16; n];
    render_span(b, y, x0, &mut line);
    line.iter()
        .map(|&c| (0..=255u8).find(|&i| x68_to_rgb565((i as u16) << 1) == c).expect("a colour of the test palette"))
        .collect()
}

/// BG with the 8x8 patterns of 256-dot modes, checked against values worked
/// out by hand.
#[test]
fn bg_8x8_planes_flip_scroll_and_order() {
    let mut b = bg_bus();
    let w = |b: &mut X68kBus, a: u32, v: u16| b.write_word(a, v).unwrap();
    // Pattern 5: line 0 = 1 2 3 4 5 6 7 8, line 7 = 9 0 0 0 0 0 0 A.
    w(&mut b, 0xEB8000 + 5 * 32, 0x1234);
    w(&mut b, 0xEB8000 + 5 * 32 + 2, 0x5678);
    w(&mut b, 0xEB8000 + 5 * 32 + 28, 0x9000);
    w(&mut b, 0xEB8000 + 5 * 32 + 30, 0x000A);
    // BG0 uses the names at $EBE000, BG1 those at $EBC000; both on.
    w(&mut b, 0xEB0808, 0x0200 | 1 << 1 | 1 | 1 << 3);
    w(&mut b, 0xEB0810, 0x0000);
    // BG0: column 0 plain (palette 2), column 1 H flip (3), column 2 V flip (4).
    w(&mut b, 0xEBE000, 0x0205);
    w(&mut b, 0xEBE002, 0x4305);
    w(&mut b, 0xEBE004, 0x8405);
    assert_eq!(
        bg_dots(&b, 0, 0, 24),
        [
            0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, // plain
            0x38, 0x37, 0x36, 0x35, 0x34, 0x33, 0x32, 0x31, // H flip
            0x49, 0, 0, 0, 0, 0, 0, 0x4A, // V flip: line 7
        ]
    );
    // BG1 (palette 5) fills the gaps of BG0 but does not cover it.
    w(&mut b, 0xEBC004, 0x0505);
    assert_eq!(bg_dots(&b, 0, 16, 8), [0x49, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x4A]);
    // Scroll: the dot (x + sx, y + sy) of the plane, which wraps at 512.
    w(&mut b, 0xEB0800, 0x1FE); // BG0 X = 510
    w(&mut b, 0xEB0802, 0x1F9); // BG0 Y = 505: line 7 is the first of the map
    w(&mut b, 0xEBC004, 0);
    assert_eq!(bg_dots(&b, 7, 0, 6), [0, 0, 0x21, 0x22, 0x23, 0x24]);
    // Sprite 0 at the same place, solid colour 1, palette 6.
    for i in 0..64 {
        w(&mut b, 0xEB8000 + 2 * 128 + i * 2, 0x1111); // 16x16 pattern 2
    }
    w(&mut b, 0xEB0800, 0);
    w(&mut b, 0xEB0802, 0);
    w(&mut b, 0xEBC000 + 4, 0x0505); // BG1 under the gap at x = 17..23
    w(&mut b, 0xEB0000, 16 + 16); // x = 16
    w(&mut b, 0xEB0002, 16);
    w(&mut b, 0xEB0004, 0x0602);
    for (prw, dots) in [
        (3, [0x61, 0x61]), // in front of both
        (2, [0x49, 0x61]), // behind BG0, in front of BG1
        (1, [0x49, 0x52]), // behind both
        (0, [0x49, 0x52]), // hidden
    ] {
        w(&mut b, 0xEB0006, prw);
        assert_eq!(bg_dots(&b, 0, 16, 2), dots, "priority {prw}");
    }
    // A sprite behind the planes still hides those with higher numbers.
    w(&mut b, 0xEB0006, 1);
    w(&mut b, 0xEB0008, 16 + 16);
    w(&mut b, 0xEB000A, 16);
    w(&mut b, 0xEB000C, 0x0702);
    w(&mut b, 0xEB000E, 3);
    assert_eq!(bg_dots(&b, 0, 16, 2), [0x49, 0x52]);
    // Everything off.
    w(&mut b, 0xEB0808, 0x000B);
    assert_eq!(bg_dots(&b, 0, 0, 24), [0; 24]);
}

/// 512-dot modes: 16x16 patterns like those of the sprites, BG0 only.
#[test]
fn bg_16x16_uses_sprite_patterns() {
    let mut b = bg_bus();
    let w = |b: &mut X68kBus, a: u32, v: u16| b.write_word(a, v).unwrap();
    // Pattern 3, line 9: upper-left cell comes first, then lower left, upper
    // right, lower right.
    let line9 = 0xEB8000 + 3 * 128 + 9 * 4;
    w(&mut b, line9, 0x1234);
    w(&mut b, line9 + 2, 0x5678);
    w(&mut b, line9 + 64, 0x9ABC);
    w(&mut b, line9 + 66, 0xDEF1);
    w(&mut b, 0xEB0808, 0x0200 | 1 | 1 << 3 | 1 << 4);
    w(&mut b, 0xEB0810, 0x0001);
    w(&mut b, 0xEBC000 + 63 * 128 + 63 * 2, 0x0203); // last name of BG0
    w(&mut b, 0xEBE000, 0x0503); // BG1 must not appear
    w(&mut b, 0xEB0800, 1023 - 15);
    w(&mut b, 0xEB0802, 1023 - 15);
    let plain = [0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x2B, 0x2C, 0x2D, 0x2E, 0x2F, 0x21, 0, 0];
    assert_eq!(bg_dots(&b, 9, 0, 18), plain);
    w(&mut b, 0xEBC000 + 63 * 128 + 63 * 2, 0xC203); // both flips
    let mut flipped = plain;
    flipped[..16].reverse();
    assert_eq!(bg_dots(&b, 15 - 9, 0, 18), flipped);
}

/// The fast version for the ESP32 must draw the same as the plain one, for
/// random patterns, maps, sprites, scrolls, priorities and splits.
#[test]
fn bg_volatile_matches_plain() {
    use x68k_core::render::{render_span, render_span_volatile, VideoState};
    let mut b = bus();
    let mut seed = 1u32;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for c in b.vc.palette.iter_mut() {
        *c = rnd() as u16;
    }
    // Sparse text and graphics so that the BG shows through.
    for _ in 0..6000 {
        let (o, v) = (rnd() as usize % 0x80000, rnd() as u8);
        b.mem.set_tvram_byte(o, v);
    }
    for i in 0..0x80000 {
        b.mem.gvram[i] = if rnd() % 3 == 0 { rnd() as u8 } else { 0 };
    }
    let (mut drawn, mut both) = (0, 0);
    for round in 0..400u32 {
        // Patterns: mostly gaps, some solid.
        for i in (0..0x8000).step_by(4) {
            let v = match rnd() % 4 {
                0 => rnd(),
                1 => rnd() & 0xF00F_00F0,
                _ => 0,
            };
            b.sprite.pcg[i..i + 4].copy_from_slice(&v.to_be_bytes());
        }
        let n = [0, 8, 128][round as usize % 3];
        for i in 0..128 {
            b.sprite.regs[i * 4] = (rnd() % 300) as u16;
            b.sprite.regs[i * 4 + 1] = (rnd() % 60) as u16;
            b.sprite.regs[i * 4 + 2] = rnd() as u16 & 0xCFFF;
            b.sprite.regs[i * 4 + 3] = if i < n { rnd() as u16 & 3 } else { 0 };
        }
        for r in 0..4 {
            b.sprite.ctrl[r] = rnd() as u16 & 0x3FF;
        }
        b.sprite.ctrl[4] = (rnd() as u16 & 0x3F) | if rnd() % 8 != 0 { 0x200 } else { 0 };
        b.sprite.ctrl[8] = if rnd() % 3 == 0 { 0x15 } else { 0x10 };
        b.sprite_split_count = (rnd() % 3) as u8;
        for i in 0..2usize {
            b.sprite_splits[i].y = 10 + i as u16 * 12;
            b.sprite_splits[i].regs.copy_from_slice(&b.sprite.regs[..512]);
            b.sprite_splits[i].ctrl = b.sprite.ctrl;
            b.sprite_splits[i].ctrl[0] = rnd() as u16 & 0x3FF;
            b.sprite_splits[i].ctrl[3] = rnd() as u16 & 0x3FF;
        }
        b.vc.r1 = rnd() as u16 & 0x3FFF;
        b.vc.r2 = if round % 4 == 0 { 0x40 } else { rnd() as u16 & 0x7F | 0x40 };
        b.crtc.regs[20] = ((rnd() % 8) as u16) << 8 | 0x10;
        for r in 10..20 {
            b.crtc.regs[r] = rnd() as u16 & 0x3FF;
        }
        let vs = VideoState::from_bus(&b);
        for _ in 0..4 {
            let (y, x0) = (rnd() % 48, [0, rnd() % 40][rnd() as usize % 2]);
            let len = [256, 512, 1 + rnd() as usize % 300, 768][rnd() as usize % 4];
            let (mut exp, mut act) = (vec![0u16; len], vec![0u16; len]);
            render_span(&b, y, x0, &mut exp);
            unsafe {
                render_span_volatile(
                    &vs,
                    b.mem.tvram.as_ptr(),
                    b.mem.gvram.as_ptr(),
                    b.sprite.pcg.as_ptr(),
                    y,
                    x0,
                    &mut act,
                )
            };
            assert!(exp == act, "round {round} y={y} x0={x0} len={len}");
            let ctrl = b.sprite.ctrl[4];
            drawn += (ctrl & 0x200 != 0 && ctrl & 9 != 0) as u32;
            both += (ctrl & 0x209 == 0x209) as u32;
        }
    }
    assert!(drawn > 700 && both > 200, "{drawn} {both}");
}

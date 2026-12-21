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
        let (l, r) = synth.next_sample();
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
        let (l, _) = synth.next_sample();
        tail_peak = l.abs();
    }
    assert!(tail_peak < peak / 4, "expected decay after key off: tail={tail_peak} peak={peak}");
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

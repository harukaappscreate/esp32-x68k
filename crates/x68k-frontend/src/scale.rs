//! Mapping the X68000 screen (up to 1024x1024, usually 768x512) to a small
//! panel such as the 320x240 ILI9341.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use x68k_core::bus::X68kBus;
use x68k_core::render;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    /// Whole screen shrunk to the panel. Each panel dot takes the per-channel
    /// maximum of the source dots it covers, so thin strokes of text survive.
    Fit,
    /// 1:1 window at (x, y).
    Crop { x: u32, y: u32 },
}

impl View {
    /// Move a Crop window, keeping it on the screen.
    pub fn pan(self, dx: i32, dy: i32, screen: (u32, u32), panel: (u32, u32)) -> View {
        match self {
            View::Crop { x, y } => View::Crop {
                x: (x as i32 + dx).clamp(0, (screen.0 as i32 - panel.0 as i32).max(0)) as u32,
                y: (y as i32 + dy).clamp(0, (screen.1 as i32 - panel.1 as i32).max(0)) as u32,
            },
            v => v,
        }
    }
}

/// Per-channel maximum of two RGB565 colours.
#[inline(always)]
pub fn max565(a: u16, b: u16) -> u16 {
    let r = (a & 0xF800).max(b & 0xF800);
    let g = (a & 0x07E0).max(b & 0x07E0);
    let bl = (a & 0x001F).max(b & 0x001F);
    r | g | bl
}

/// Fill `out` (one panel row, RGB565) from source lines with a source-line
/// renderer. `line(y, buf)` renders source line `y` (`sw` dots) into `buf`.
/// Panel row `y` of `ph` rows covers source rows [y*sh/ph, (y+1)*sh/ph);
/// at most two of them are sampled.
pub fn fit_row_with(
    y: usize,
    sw: usize,
    sh: usize,
    ph: usize,
    scratch: &mut [u16],
    out: &mut [u16],
    mut line: impl FnMut(u32, &mut [u16]),
) {
    let pw = out.len();
    let y0 = y * sh / ph;
    let y1 = ((y + 1) * sh / ph).max(y0 + 1).min(sh);
    out.fill(0);
    let mut rows = [y0, y1 - 1];
    if rows[1] == rows[0] {
        rows[1] = usize::MAX;
    }
    for &sy in rows.iter().filter(|&&r| r != usize::MAX) {
        let buf = &mut scratch[..sw];
        line(sy as u32, buf);
        for (x, o) in out.iter_mut().enumerate() {
            let x0 = x * sw / pw;
            let x1 = ((x + 1) * sw / pw).max(x0 + 1).min(sw);
            let mut c = *o;
            for &p in &buf[x0..x1] {
                c = max565(c, p);
            }
            *o = c;
        }
    }
}

/// One panel row of `view` for a panel of `ph` rows (`out.len()` dots wide),
/// using a caller-supplied span renderer `span(y, x0, dst)`.
/// `scratch` must hold one full source line (1024 dots).
pub fn panel_row_with(
    sw: u32,
    sh: u32,
    view: View,
    y: usize,
    ph: usize,
    scratch: &mut [u16],
    out: &mut [u16],
    mut span: impl FnMut(u32, u32, &mut [u16]),
) {
    let (sw, sh) = (sw as usize, sh as usize);
    match view {
        View::Fit => fit_row_with(y, sw, sh, ph, scratch, out, |sy, buf| span(sy, 0, buf)),
        View::Crop { x, y: y0 } => {
            let x_off = (x as usize).min(sw.saturating_sub(out.len()));
            let y_off = (y0 as usize).min(sh.saturating_sub(ph));
            let sy = y + y_off;
            if sy < sh && x_off < sw {
                let n = out.len().min(sw - x_off);
                span(sy as u32, x_off as u32, &mut out[..n]);
                out[n..].fill(0);
            } else {
                out.fill(0);
            }
        }
    }
}

/// One panel row of `view` for a panel of `ph` rows (`out.len()` dots wide).
/// `scratch` must hold one full source line (1024 dots).
pub fn panel_row(bus: &X68kBus, view: View, y: usize, ph: usize, scratch: &mut [u16], out: &mut [u16]) {
    let (sw, sh) = render::screen_size(bus);
    panel_row_with(sw, sh, view, y, ph, scratch, out, |sy, x0, dst| render::render_span(bus, sy, x0, dst));
}

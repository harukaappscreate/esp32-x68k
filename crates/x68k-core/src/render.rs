//! Screen composition: text, sprite/BG, and graphic planes to RGB565.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Rendering is per line so that a small display can render only the lines
//! it shows.

use crate::bus::{SpriteSplit, X68kBus, MAX_SPRITE_SPLITS};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// X68000 colour (GGGGGRRRRRBBBBBI) to RGB565.
#[inline(always)]
pub fn x68_to_rgb565(c: u16) -> u16 {
    let g = (c >> 11) & 0x1F;
    let r = (c >> 6) & 0x1F;
    let b = (c >> 1) & 0x1F;
    let i = c & 1;
    (r << 11) | (((g << 1) | i) << 5) | b
}

/// Size of the visible screen in dots.
pub fn screen_size(bus: &X68kBus) -> (u32, u32) {
    (bus.crtc.display_width(), bus.crtc.display_height())
}

/// Which memories can be seen at all: the first and the second half of GVRAM
/// (as `crate::bus` stores it), TVRAM. Programs that draw into a page while
/// they show another one switch these from picture to picture.
pub fn memories_shown(crtc_r20: u16, vc_r2: u16) -> [bool; 3] {
    let mode = (crtc_r20 >> 8) & 7;
    let on = |pages: u16| vc_r2 & pages != 0;
    let (low, high) = match mode {
        4..=7 => (on(0x10), on(0x10)),
        0 | 1 => (on(0x3), on(0xC)),
        _ => (on(0xF), on(0xF)),
    };
    [low, high, on(0x20)]
}

/// Render line `y` (0-based within the visible screen) into `out`
/// (RGB565, `out.len()` dots).
pub fn render_line(bus: &X68kBus, y: u32, out: &mut [u16]) {
    render_span(bus, y, 0, out);
}

/// Front-to-back order of the 3 top-level layers from VC R1:
/// `0 = Text`, `1 = Sprite`, `2 = Graphic`. Smaller priority value = in front;
/// ties break as Text > Sprite > Graphic.
#[inline(always)]
fn layer_order(vc_r1: u16) -> [u8; 3] {
    let mut items = [
        ((vc_r1 >> 10) & 3, 0u8), // Text
        ((vc_r1 >> 12) & 3, 1u8), // Sprite
        ((vc_r1 >> 8) & 3, 2u8),  // Graphic
    ];
    if items[1] < items[0] {
        items.swap(0, 1);
    }
    if items[2] < items[1] {
        items.swap(1, 2);
        if items[1] < items[0] {
            items.swap(0, 1);
        }
    }
    [items[0].1, items[1].1, items[2].1]
}

#[inline(always)]
fn compose_layers(order: [u8; 3], pal: &[u16], text_c: u16, sp_c: u8, gr: Option<u16>) -> u16 {
    for layer in order {
        match layer {
            0 => {
                if text_c != 0 {
                    return pal[256 + text_c as usize];
                }
            }
            1 => {
                if sp_c != 0 {
                    return pal[256 + sp_c as usize];
                }
            }
            _ => {
                if let Some(c) = gr {
                    return c;
                }
            }
        }
    }
    pal[256]
}

#[inline(always)]
fn compose_layers_rgb565(order: [u8; 3], pal565: &[u16; 512], text_c: u8, sp_c: u8, gr: Option<u16>) -> u16 {
    for layer in order {
        match layer {
            0 => {
                if text_c != 0 {
                    return pal565[256 + text_c as usize];
                }
            }
            1 => {
                if sp_c != 0 {
                    return pal565[256 + sp_c as usize];
                }
            }
            _ => {
                if let Some(c) = gr {
                    return c;
                }
            }
        }
    }
    pal565[256]
}

#[inline(always)]
fn front_non_graphic(layers: [u8; 3], pal565: &[u16; 512], text_c: u8, sp_c: u8) -> Option<u16> {
    for &layer in &layers[..2] {
        match layer {
            0 => {
                if text_c != 0 {
                    return Some(pal565[256 + text_c as usize]);
                }
            }
            1 => {
                if sp_c != 0 {
                    return Some(pal565[256 + sp_c as usize]);
                }
            }
            _ => break,
        }
    }
    None
}

/// Convert the 512-entry X68000 palette (`GGGGGRRRRRBBBBBI`) to RGB565 once per frame.
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub fn palette_to_rgb565(vc_palette: &[u16; 512], out: &mut [u16; 512]) {
    for (dst, &src) in out.iter_mut().zip(vc_palette.iter()) {
        *dst = x68_to_rgb565(src);
    }
}

/// One BG plane as set by the CYNTHIA control registers ($EB0800-$EB0811).
///
/// A plane is a map of 64x64 patterns. In 256-dot modes a pattern is 8x8
/// dots and there are two planes; in 512-dot modes it is 16x16 dots (laid out
/// like a sprite) and only BG0 exists.
#[derive(Clone, Copy)]
struct BgPlane {
    /// Offset of the name table in `pcg`: $EBC000 or $EBE000.
    names: usize,
    sx: u32,
    sy: u32,
    /// log2 of the pattern size in dots: 3 or 4.
    shift: u32,
}

impl BgPlane {
    /// Plane `n` (0 or 1), if it is switched on.
    #[inline(always)]
    fn from_ctrl(ctrl: &[u16; 9], n: usize) -> Option<BgPlane> {
        let bits = ctrl[4] >> (n * 3);
        let large = ctrl[8] & 3 != 0;
        if bits & 1 == 0 || (large && n == 1) {
            return None;
        }
        Some(BgPlane {
            names: if bits & 2 != 0 { 0x6000 } else { 0x4000 },
            sx: ctrl[n * 2] as u32,
            sy: ctrl[n * 2 + 1] as u32,
            shift: if large { 4 } else { 3 },
        })
    }

    /// Dot (`x`, `y`) of the screen: `0` for transparent or
    /// `(pal_blk << 4) | color`. Plain version of [`raster_bg_volatile`].
    fn pixel(&self, pcg: &[u8], x: u32, y: u32) -> u8 {
        let size = 1u32 << self.shift;
        let bx = (x + self.sx) & (64 * size - 1);
        let by = (y + self.sy) & (64 * size - 1);
        let at = self.names + ((by >> self.shift) * 64 + (bx >> self.shift)) as usize * 2;
        let (attr, pat) = (pcg[at], pcg[at + 1] as usize);
        let px = if attr & 0x40 != 0 { size - 1 - (bx & (size - 1)) } else { bx & (size - 1) };
        let py = if attr & 0x80 != 0 { size - 1 - (by & (size - 1)) } else { by & (size - 1) };
        // 16x16: upper left, lower left, upper right, lower right 8x8 cell.
        let cell = (pat << (self.shift * 2 - 1)) + ((px >> 3) << 6) as usize;
        let b = pcg[(cell + (py * 4 + ((px & 7) >> 1)) as usize) & 0x7FFF];
        let c = if px & 1 == 0 { b >> 4 } else { b & 0xF };
        if c != 0 {
            ((attr & 0xF) << 4) | c
        } else {
            0
        }
    }
}

/// Rasterize CYNTHIA sprites and BG planes for one horizontal span
/// `[x0, x0 + out.len())` on line `y`. `out` holds `0` for transparent or
/// `(pal_blk << 4) | color` (`color` 1..15) indexing `pal[256 + val]`.
///
/// Where sprites overlap, the lowest number wins, and only then its priority
/// (register 3) puts it behind both planes (1), between them (2) or in front
/// (3): a sprite hidden by a plane still hides the sprites with higher
/// numbers.
fn raster_sprites_bg(regs: &[u16], ctrl: &[u16; 9], pcg: &[u8], y: u32, x0: u32, out: &mut [u8]) {
    let mut pri = vec![0u8; out.len()];
    raster_sprites(regs, pcg, y, x0, out, &mut pri);
    let bg = [BgPlane::from_ctrl(ctrl, 0), BgPlane::from_ctrl(ctrl, 1)];
    for (i, (px, pri)) in out.iter_mut().zip(pri).enumerate() {
        let dot = |n: usize| bg[n].map_or(0, |p| p.pixel(pcg, x0 + i as u32, y));
        let front_to_back = match pri {
            1 => [dot(0), dot(1), *px],
            2 => [dot(0), *px, dot(1)],
            _ => [*px, dot(0), dot(1)],
        };
        *px = front_to_back.into_iter().find(|&c| c != 0).unwrap_or(0);
    }
}

/// The sprites alone; `pri` gets the priority field of the sprite at each dot.
fn raster_sprites(regs: &[u16], pcg: &[u8], y: u32, x0: u32, out: &mut [u8], pri: &mut [u8]) {
    let len = out.len() as i32;
    let x0_i = x0 as i32;
    let x1_i = x0_i + len;
    let y_i = y as i32;
    let mut line_sprites = 0u32;
    for i in 0..128 {
        let base = i * 4;
        if (regs[base + 3] & 3) == 0 {
            continue;
        }
        let sy = (regs[base + 1] & 0x3FF) as i32 - 16;
        let dy = y_i - sy;
        if !(0..16).contains(&dy) {
            continue;
        }
        line_sprites += 1;
        if line_sprites > 32 {
            break;
        }
        let sx = (regs[base] & 0x3FF) as i32 - 16;
        if sx + 16 <= x0_i || sx >= x1_i {
            continue;
        }
        let attr = regs[base + 2];
        let pat = (attr & 0xFF) as usize;
        let pal_hi = (((attr >> 8) & 0xF) as u8) << 4;
        let hflip = (attr & 0x4000) != 0;
        let vflip = (attr & 0x8000) != 0;
        let py = if vflip { 15 - dy as usize } else { dy as usize };
        let pat_row = (pat << 7) + (py << 2);
        for dx in 0..16usize {
            let screen_x = sx + dx as i32;
            if screen_x < x0_i || screen_x >= x1_i {
                continue;
            }
            let dst_idx = (screen_x - x0_i) as usize;
            if out[dst_idx] != 0 {
                continue;
            }
            let px = if hflip { 15 - dx } else { dx };
            let half = (px >> 3) << 6;
            let byte_off = (pat_row + half + ((px & 7) >> 1)) & 0x7FFF;
            let b = pcg[byte_off];
            let c = if px & 1 == 0 { b >> 4 } else { b & 0x0F };
            if c != 0 {
                out[dst_idx] = pal_hi | c;
                pri[dst_idx] = (regs[base + 3] & 3) as u8;
            }
        }
    }
}

/// Render `out.len()` dots of line `y`, starting at dot `x0`.
pub fn render_span(bus: &X68kBus, y: u32, x0: u32, out: &mut [u16]) {
    let vc = &bus.vc;
    let crtc = &bus.crtc;
    let r2 = vc.r2;
    let text_on = r2 & 0x20 != 0;
    let (sp_regs, sp_ctrl) = bus.sprite_state_for_line(y);
    let sp_on = (r2 & 0x40 != 0) && (sp_ctrl[4] & 0x0200 != 0);
    let gr_on = r2 & 0x1F;
    let pal = &vc.palette;
    let layers = layer_order(vc.r1);

    let tsx = (crtc.regs[10] & 0x3FF) as u32;
    let tsy = (crtc.regs[11] & 0x3FF) as u32;
    let ty = (y + tsy) & 1023;
    let tv = &bus.mem.tvram;
    let trow = (ty * 128) as usize;

    let mode = (crtc.regs[20] >> 8) & 7;
    let gv = &bus.mem.gvram;
    // Graphic page order from VC R1 bits 7-0 (2 bits per priority slot).
    let mut order = [0usize; 4];
    for (slot, o) in order.iter_mut().enumerate() {
        *o = ((vc.r1 >> (slot * 2)) & 3) as usize;
    }

    let mut sp_buf = [0u8; 1024];
    let sp_len = out.len().min(sp_buf.len());
    let sp_buf = &mut sp_buf[..sp_len];
    if sp_on {
        raster_sprites_bg(sp_regs, sp_ctrl, &bus.sprite.pcg, y, x0, sp_buf);
    }

    for (xi, px) in out.iter_mut().enumerate() {
        let x = xi as u32 + x0;
        // Text.
        let mut text_c = 0u16;
        if text_on {
            let tx = (x + tsx) & 1023;
            let byte = trow + (tx >> 3) as usize;
            let bit = 7 - (tx & 7);
            let c = ((tv[byte] >> bit) & 1)
                | (((tv[0x20000 + byte] >> bit) & 1) << 1)
                | (((tv[0x40000 + byte] >> bit) & 1) << 2)
                | (((tv[0x60000 + byte] >> bit) & 1) << 3);
            text_c = c as u16;
        }
        // Sprite.
        let sp_c = if sp_on && xi < sp_len { sp_buf[xi] } else { 0 };
        // Graphics.
        let mut gr: Option<u16> = None;
        if gr_on != 0 {
            gr = graphic_pixel(crtc, gv, pal, mode, gr_on, &order, x, y);
        }
        let colour = compose_layers(layers, pal, text_c, sp_c, gr);
        *px = x68_to_rgb565(colour);
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn graphic_pixel(
    crtc: &crate::crtc::Crtc,
    gv: &[u8],
    pal: &[u16],
    mode: u16,
    on: u16,
    order: &[usize; 4],
    x: u32,
    y: u32,
) -> Option<u16> {
    let scroll = |p: usize| ((crtc.regs[12 + 2 * p] & 0x3FF) as u32, (crtc.regs[13 + 2 * p] & 0x3FF) as u32);
    if mode & 4 != 0 {
        if on & 0x10 == 0 {
            return None;
        }
        let (sx, sy) = scroll(0);
        let gx = (x + sx) & 1023;
        let gy = (y + sy) & 1023;
        let p = (gx >> 9) | ((gy >> 9) << 1);
        let i = ((gy & 511) * 512 + (gx & 511)) as usize;
        let byte_off = (((p >> 1) as usize) << 18) + i;
        let v = (gv[byte_off] >> ((p & 1) * 4)) & 0xF;
        return if v != 0 { Some(pal[v as usize]) } else { None };
    }
    match mode & 3 {
        0 => {
            for &p in order.iter() {
                if on & (1 << p) == 0 {
                    continue;
                }
                let (sx, sy) = scroll(p);
                let gx = (x + sx) & 511;
                let gy = (y + sy) & 511;
                let i = (gy * 512 + gx) as usize;
                let byte_off = ((p >> 1) << 18) + i;
                let v = (gv[byte_off] >> ((p & 1) * 4)) & 0xF;
                if v != 0 {
                    return Some(pal[v as usize]);
                }
            }
            None
        }
        1 => {
            for &p in order.iter().take(2) {
                let p = p & 1;
                if on & (3 << (p * 2)) == 0 {
                    continue;
                }
                let (sx, sy) = scroll(p * 2);
                let gx = (x + sx) & 511;
                let gy = (y + sy) & 511;
                let i = (gy * 512 + gx) as usize;
                let v = gv[(p << 18) + i];
                if v != 0 {
                    return Some(pal[v as usize]);
                }
            }
            None
        }
        _ => {
            if on & 0xF == 0 {
                return None;
            }
            let (sx, sy) = scroll(0);
            let gx = (x + sx) & 511;
            let gy = (y + sy) & 511;
            let i = (gy * 512 + gx) as usize;
            let v = (gv[i] as u16) | ((gv[0x40000 + i] as u16) << 8);
            if v != 0 {
                Some(v)
            } else {
                None
            }
        }
    }
}

/// Snapshot of the small video register state needed to render a frame
/// (used when rendering concurrently on a second CPU core).
#[derive(Clone)]
pub struct VideoState {
    pub crtc_regs: [u16; 24],
    pub vc_palette: [u16; 512],
    pub vc_r1: u16,
    pub vc_r2: u16,
    pub sprite_regs: [u16; 512],
    pub sprite_ctrl: [u16; 9],
    pub sprite_splits: Box<[SpriteSplit]>,
    pub sprite_split_count: u8,
    /// Bitmask of the 1024 TVRAM rows that contain at least one non-zero byte.
    pub tvram_nonempty: [u32; 32],
    pub screen_w: u32,
    pub screen_h: u32,
}

impl VideoState {
    pub fn from_bus(bus: &X68kBus) -> Self {
        let mut s = Self::blank();
        s.update_from_bus(bus);
        s
    }

    /// All registers 0.
    pub fn blank() -> Self {
        Self {
            crtc_regs: [0; 24],
            vc_palette: [0; 512],
            vc_r1: 0,
            vc_r2: 0,
            sprite_regs: [0; 512],
            sprite_ctrl: [0; 9],
            sprite_splits: vec![SpriteSplit::empty(); MAX_SPRITE_SPLITS].into_boxed_slice(),
            sprite_split_count: 0,
            tvram_nonempty: [0; 32],
            screen_w: 768,
            screen_h: 512,
        }
    }

    pub fn update_from_bus(&mut self, bus: &X68kBus) {
        self.crtc_regs = bus.crtc.regs;
        let n = bus.vc.palette.len().min(512);
        self.vc_palette[..n].copy_from_slice(&bus.vc.palette[..n]);
        self.vc_r1 = bus.vc.r1;
        self.vc_r2 = bus.vc.r2;
        self.sprite_regs.copy_from_slice(&bus.sprite.regs[..512]);
        self.sprite_ctrl = bus.sprite.ctrl;
        let sc = bus.sprite_split_count.min(MAX_SPRITE_SPLITS as u8);
        self.sprite_split_count = sc;
        for i in 0..sc as usize {
            self.sprite_splits[i].y = bus.sprite_splits[i].y;
            self.sprite_splits[i].regs.copy_from_slice(&bus.sprite_splits[i].regs);
            self.sprite_splits[i].ctrl = bus.sprite_splits[i].ctrl;
        }
        let nz = &bus.mem.tvram_row_nz;
        for w in 0..32 {
            let mut bits = 0u32;
            let base = w * 32;
            for b in 0..32 {
                if nz[base + b] != 0 {
                    bits |= 1u32 << b;
                }
            }
            self.tvram_nonempty[w] = bits;
        }
        let (w, h) = screen_size(bus);
        self.screen_w = w;
        self.screen_h = h;
    }

    /// Copy snapshot fields without heap allocation (copies only active sprite splits).
    pub fn copy_from(&mut self, other: &VideoState) {
        self.crtc_regs = other.crtc_regs;
        self.vc_palette.copy_from_slice(&other.vc_palette);
        self.vc_r1 = other.vc_r1;
        self.vc_r2 = other.vc_r2;
        self.sprite_regs.copy_from_slice(&other.sprite_regs);
        self.sprite_ctrl = other.sprite_ctrl;
        let sc = other.sprite_split_count.min(MAX_SPRITE_SPLITS as u8);
        self.sprite_split_count = sc;
        for i in 0..sc as usize {
            self.sprite_splits[i].y = other.sprite_splits[i].y;
            self.sprite_splits[i].regs.copy_from_slice(&other.sprite_splits[i].regs);
            self.sprite_splits[i].ctrl = other.sprite_splits[i].ctrl;
        }
        self.tvram_nonempty = other.tvram_nonempty;
        self.screen_w = other.screen_w;
        self.screen_h = other.screen_h;
    }

    /// Sprite registers and BG scroll/control of a band between splits.
    #[inline(always)]
    pub fn sprite_state_for_band(&self, band: usize) -> (&[u16; 512], &[u16; 9]) {
        if band < self.sprite_split_count as usize {
            let s = &self.sprite_splits[band];
            (&s.regs, &s.ctrl)
        } else {
            (&self.sprite_regs, &self.sprite_ctrl)
        }
    }

    #[inline(always)]
    pub fn split_y(&self, band: usize) -> u32 {
        if band < self.sprite_split_count as usize {
            self.sprite_splits[band].y as u32
        } else {
            u32::MAX
        }
    }

    /// The band that line `y` belongs to.
    #[inline]
    pub fn band_for_line(&self, y: u32) -> usize {
        let n = self.sprite_split_count as usize;
        self.sprite_splits[..n].iter().position(|s| y < s.y as u32).unwrap_or(n)
    }
}

/// Pre-unpacked active sprite entry for fast per-frame rendering.
#[derive(Clone, Copy)]
struct ActiveSprite {
    sx: i16,
    sy: i16,
    pat_base: u16,
    pal_hi: u8,
    flags: u8, // bit 0 = hflip, bit 1 = vflip, bits 2-3 = priority against BG
}

impl ActiveSprite {
    const EMPTY: Self = Self { sx: 0, sy: 0, pat_base: 0, pal_hi: 0, flags: 0 };
}

/// Active sprite list filtered once per frame/split from CYNTHIA sprite registers
/// and bucketed into 16 horizontal strips (16 px tall each for `y = 0..256`).
pub struct SpriteList {
    count: usize,
    items: [ActiveSprite; 128],
    strip_counts: [u8; 16],
    strip_idx: [[u8; 32]; 16],
    overflow: bool,
    /// Sprites and BG are switched on ($EB0808 bit 9).
    display: bool,
    bg: [Option<BgPlane>; 2],
}

impl SpriteList {
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn from_state(vs: &VideoState, band: usize) -> Self {
        let mut list = Self {
            count: 0,
            items: [ActiveSprite::EMPTY; 128],
            strip_counts: [0; 16],
            strip_idx: [[0; 32]; 16],
            overflow: false,
            display: false,
            bg: [None; 2],
        };
        list.load_state(vs, band);
        list
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn load_state(&mut self, vs: &VideoState, band: usize) {
        let (regs, ctrl) = vs.sprite_state_for_band(band);
        self.display = ctrl[4] & 0x0200 != 0;
        self.bg = [BgPlane::from_ctrl(ctrl, 0), BgPlane::from_ctrl(ctrl, 1)];
        self.count = 0;
        self.strip_counts = [0; 16];
        self.overflow = false;
        let mut count = 0usize;
        for i in 0..128 {
            let base = i * 4;
            if (regs[base + 3] & 3) == 0 {
                continue;
            }
            let sx = (regs[base] & 0x3FF) as i16 - 16;
            let sy = (regs[base + 1] & 0x3FF) as i16 - 16;
            let attr = regs[base + 2];
            let pat_base = (attr & 0xFF) << 7;
            let pal_hi = (((attr >> 8) & 0xF) as u8) << 4;
            let mut flags = ((regs[base + 3] & 3) as u8) << 2;
            if (attr & 0x4000) != 0 {
                flags |= 1;
            }
            if (attr & 0x8000) != 0 {
                flags |= 2;
            }
            self.items[count] = ActiveSprite { sx, sy, pat_base, pal_hi, flags };
            let sy_i = sy as i32;
            if sy_i + 16 > 0 && sy_i < 256 {
                let s0 = (sy_i.max(0) >> 4) as usize;
                let s1 = ((sy_i + 15).min(255) >> 4) as usize;
                for s in s0..=s1 {
                    let c = self.strip_counts[s] as usize;
                    if c < 32 {
                        self.strip_idx[s][c] = count as u8;
                        self.strip_counts[s] = (c + 1) as u8;
                    } else {
                        self.overflow = true;
                    }
                }
            }
            count += 1;
        }
        self.count = count;
    }
}

/// Volatile raw-pointer sprite rasterizer using a pre-filtered [`SpriteList`].
/// Returns `true` if at least one non-zero sprite pixel was written to `out`.
///
/// # Safety
/// `pcg` must point to at least `0x8000` valid bytes for the duration of the call.
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
unsafe fn raster_sprites_list_volatile(list: &SpriteList, pcg: *const u8, y: u32, x0: u32, out: &mut [u8]) -> bool {
    unsafe { raster_sprites_impl::<false>(list, pcg, y, x0, out, &mut []) != 0 }
}

/// Dots handled at once by [`raster_sprites_bg_volatile`] (stack buffers).
const SP_CHUNK: usize = 512;

/// Sprites and BG planes of one line, like [`raster_sprites_bg`]. `out` must
/// be all zero. Returns `true` if anything was drawn.
///
/// # Safety
/// `pcg` must point to at least `0x8000` valid bytes for the duration of the call.
#[inline(never)]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
unsafe fn raster_sprites_bg_volatile(list: &SpriteList, pcg: *const u8, y: u32, mut x0: u32, out: &mut [u8]) -> bool {
    let mut any = false;
    for out in out.chunks_mut(SP_CHUNK) {
        let mut dots = [0u8; SP_CHUNK];
        let mut pri = [0u8; SP_CHUNK];
        let n = out.len();
        // Which priorities occur on this line (bits 1..=3).
        let seen = if list.count == 0 {
            0
        } else {
            unsafe { raster_sprites_impl::<true>(list, pcg, y, x0, &mut dots[..n], &mut pri[..n]) }
        };
        any |= seen != 0;
        // Back to front. A sprite dot of a lower number has already replaced
        // the ones behind it, whatever their priorities.
        for level in 1..=3u8 {
            if seen & (1 << level) != 0 {
                for ((d, &s), &p) in out.iter_mut().zip(&dots[..n]).zip(&pri[..n]) {
                    if p == level {
                        *d = s;
                    }
                }
            }
            if level < 3 {
                if let Some(plane) = &list.bg[2 - level as usize] {
                    any |= unsafe { raster_bg_volatile(plane, pcg, y, x0, out) };
                }
            }
        }
        x0 += n as u32;
    }
    any
}

/// Draw the opaque dots of a BG plane over `out`. Returns `true` if there
/// were any.
///
/// # Safety
/// `pcg` must point to at least `0x8000` valid bytes for the duration of the call.
#[inline(never)]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
unsafe fn raster_bg_volatile(plane: &BgPlane, pcg: *const u8, y: u32, x0: u32, out: &mut [u8]) -> bool {
    let shift = plane.shift;
    let size = 1u32 << shift;
    let mask = 64 * size - 1;
    let by = (y + plane.sy) & mask;
    let names = plane.names + (by >> shift) as usize * 128;
    let line = by & (size - 1);
    let read = |o: usize| unsafe { pcg.add(o & 0x7FFF).read_volatile() };
    let aligned = (pcg as usize) & 3 == 0;
    let mut bx = (x0 + plane.sx) & mask;
    let mut any = false;
    let mut rest = out;
    while !rest.is_empty() {
        // One 8-dot cell (half a pattern when they are 16 dots wide).
        let skip = (bx & 7) as usize;
        let run = (8 - skip).min(rest.len());
        let (dst, tail) = core::mem::take(&mut rest).split_at_mut(run);
        rest = tail;
        let at = names + (bx >> shift) as usize * 2;
        let (attr, pat) = (read(at), read(at + 1) as usize);
        let hflip = attr & 0x40 != 0;
        let py = if attr & 0x80 != 0 { size - 1 - line } else { line };
        let mut cell = (pat << (shift * 2 - 1)) + py as usize * 4;
        if shift == 4 && ((bx & 8 != 0) != hflip) {
            cell += 64;
        }
        bx = (bx + run as u32) & mask;
        // Eight dots, the leftmost in the top bits.
        let mut w = if aligned {
            unsafe { (pcg.add(cell & 0x7FFC) as *const u32).read_volatile() }
        } else {
            u32::from_ne_bytes([read(cell), read(cell + 1), read(cell + 2), read(cell + 3)])
        };
        if w == 0 {
            continue;
        }
        w = u32::from_be(w);
        let pal_hi = (attr & 0xF) << 4;
        if hflip {
            w >>= skip * 4;
            for d in dst {
                let c = (w & 0xF) as u8;
                if c != 0 {
                    *d = pal_hi | c;
                    any = true;
                }
                w >>= 4;
            }
        } else {
            w <<= skip * 4;
            for d in dst {
                let c = (w >> 28) as u8;
                if c != 0 {
                    *d = pal_hi | c;
                    any = true;
                }
                w <<= 4;
            }
        }
    }
    any
}

/// Body of the two sprite rasterizers. With `BG`, `pri` (as long as `out`)
/// gets the priority of the sprite at each dot. Returns the priorities seen
/// as bits 1..=3 (just bit 0 without `BG`).
///
/// # Safety
/// `pcg` must point to at least `0x8000` valid bytes for the duration of the call.
#[inline(always)]
unsafe fn raster_sprites_impl<const BG: bool>(
    list: &SpriteList,
    pcg: *const u8,
    y: u32,
    x0: u32,
    out: &mut [u8],
    pri: &mut [u8],
) -> u32 {
    let x0_i = x0 as i32;
    let x1_i = x0_i + out.len() as i32;
    let y_i = y as i32;
    let use_strip = y < 256 && !list.overflow;
    let strip = if use_strip { (y >> 4) as usize } else { 0 };
    let iter_len = if use_strip { list.strip_counts[strip] as usize } else { list.count };
    let mut line_sprites = 0u32;
    let mut seen = 0u32;
    for pos in 0..iter_len {
        let sp = if use_strip {
            &list.items[list.strip_idx[strip][pos] as usize]
        } else {
            &list.items[pos]
        };
        let dy = y_i - sp.sy as i32;
        if !(0..16).contains(&dy) {
            continue;
        }
        line_sprites += 1;
        if line_sprites > 32 {
            break;
        }
        let sx = sp.sx as i32;
        if sx + 16 <= x0_i || sx >= x1_i {
            continue;
        }
        let hflip = (sp.flags & 1) != 0;
        let vflip = (sp.flags & 2) != 0;
        let py = if vflip { 15 - dy as usize } else { dy as usize };
        let pat_row = sp.pat_base as usize + (py << 2);
        let mut row_bytes = [0u8; 8];
        if ((pcg as usize) & 3) == 0 {
            let w0 = unsafe { (pcg.add(pat_row & 0x7FFF) as *const u32).read_volatile() };
            let w1 = unsafe { (pcg.add((pat_row + 64) & 0x7FFF) as *const u32).read_volatile() };
            if (w0 | w1) == 0 {
                continue;
            }
            row_bytes[0..4].copy_from_slice(&w0.to_ne_bytes());
            row_bytes[4..8].copy_from_slice(&w1.to_ne_bytes());
        } else {
            let mut acc = 0u8;
            for k in 0..4 {
                let b0 = unsafe { pcg.add((pat_row + k) & 0x7FFF).read_volatile() };
                let b1 = unsafe { pcg.add((pat_row + 64 + k) & 0x7FFF).read_volatile() };
                row_bytes[k] = b0;
                row_bytes[4 + k] = b1;
                acc |= b0 | b1;
            }
            if acc == 0 {
                continue;
            }
        }
        let pal_hi = sp.pal_hi;
        let prio = sp.flags >> 2;
        let bit = if BG { 1u32 << prio } else { 1 };
        if sx >= x0_i && sx + 16 <= x1_i {
            // Unclipped sprite fast path: process 2 pixels per byte with one hflip branch.
            let dst_off = (sx - x0_i) as usize;
            let dst = &mut out[dst_off..dst_off + 16];
            if !hflip {
                for k in 0..8 {
                    let b = row_bytes[k];
                    if b == 0 {
                        continue;
                    }
                    let c0 = b >> 4;
                    if c0 != 0 && dst[2 * k] == 0 {
                        dst[2 * k] = pal_hi | c0;
                        if BG {
                            pri[dst_off + 2 * k] = prio;
                        }
                        seen |= bit;
                    }
                    let c1 = b & 0x0F;
                    if c1 != 0 && dst[2 * k + 1] == 0 {
                        dst[2 * k + 1] = pal_hi | c1;
                        if BG {
                            pri[dst_off + 2 * k + 1] = prio;
                        }
                        seen |= bit;
                    }
                }
            } else {
                for k in 0..8 {
                    let b = row_bytes[7 - k];
                    if b == 0 {
                        continue;
                    }
                    let c0 = b & 0x0F;
                    if c0 != 0 && dst[2 * k] == 0 {
                        dst[2 * k] = pal_hi | c0;
                        if BG {
                            pri[dst_off + 2 * k] = prio;
                        }
                        seen |= bit;
                    }
                    let c1 = b >> 4;
                    if c1 != 0 && dst[2 * k + 1] == 0 {
                        dst[2 * k + 1] = pal_hi | c1;
                        if BG {
                            pri[dst_off + 2 * k + 1] = prio;
                        }
                        seen |= bit;
                    }
                }
            }
        } else {
            let dx_start = (x0_i - sx).max(0) as usize;
            let dx_end = (x1_i - sx).min(16) as usize;
            for dx in dx_start..dx_end {
                let dst_idx = (sx + dx as i32 - x0_i) as usize;
                if out[dst_idx] != 0 {
                    continue;
                }
                let px = if hflip { 15 - dx } else { dx };
                let b = row_bytes[px >> 1];
                let c = if (px & 1) == 0 { b >> 4 } else { b & 0x0F };
                if c != 0 {
                    out[dst_idx] = pal_hi | c;
                    if BG {
                        pri[dst_idx] = prio;
                    }
                    seen |= bit;
                }
            }
        }
    }
    seen
}

/// Render `out.len()` dots of line `y`, starting at dot `x0`, using a
/// [`VideoState`] snapshot, a pre-converted RGB565 palette, a pre-filtered
/// [`SpriteList`], and volatile reads from raw VRAM pointers so a second core
/// can read VRAM concurrently while the CPU core writes to it.
///
/// # Safety
/// `tvram` must point to at least `0x80000` valid bytes, `gvram` to at
/// least `0x80000` valid bytes (planar low/high), and `pcg` to at least
/// `0x8000` valid bytes for the duration of the call.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub unsafe fn render_span_volatile_fast(
    vs: &VideoState,
    pal565: &[u16; 512],
    sprites: &SpriteList,
    tvram: *const u8,
    gvram: *const u8,
    pcg: *const u8,
    y: u32,
    x0: u32,
    out: &mut [u16],
) {
    let r2 = vs.vc_r2;
    let sp_on = (r2 & 0x40 != 0) && sprites.display;
    let bg_on = sprites.bg[0].is_some() || sprites.bg[1].is_some();
    let gr_on = r2 & 0x1F;
    let layers = layer_order(vs.vc_r1);

    let tsx = (vs.crtc_regs[10] & 0x3FF) as u32;
    let tsy = (vs.crtc_regs[11] & 0x3FF) as u32;
    let ty = (y + tsy) & 1023;
    let trow = (ty * 128) as usize;
    let text_on = (r2 & 0x20 != 0) && ((vs.tvram_nonempty[(ty >> 5) as usize] >> (ty & 31)) & 1) != 0;

    let mode = (vs.crtc_regs[20] >> 8) & 7;
    if gr_on == 0 && !sp_on {
        if !text_on {
            out.fill(pal565[256]);
            return;
        }
        let tpal = &pal565[256..272];
        let bg = tpal[0];
        let mut i = 0;
        let len = out.len();
        while i < len {
            let tx = (x0 + i as u32 + tsx) & 1023;
            let byte = (trow + (tx >> 3) as usize) & 0x1FFFF;
            let b0 = unsafe { tvram.add(byte).read_volatile() };
            let b1 = unsafe { tvram.add(0x20000 + byte).read_volatile() };
            let b2 = unsafe { tvram.add(0x40000 + byte).read_volatile() };
            let b3 = unsafe { tvram.add(0x60000 + byte).read_volatile() };
            let start_bit = (tx & 7) as usize;
            let run = (8 - start_bit).min(len - i);
            if (b0 | b1 | b2 | b3) == 0 {
                out[i..i + run].fill(bg);
            } else {
                for k in 0..run {
                    let bit = 7 - (start_bit + k);
                    let c = ((b0 >> bit) & 1)
                        | (((b1 >> bit) & 1) << 1)
                        | (((b2 >> bit) & 1) << 2)
                        | (((b3 >> bit) & 1) << 3);
                    out[i + k] = tpal[c as usize];
                }
            }
            i += run;
        }
        return;
    }

    let tx_len = out.len().min(1024);
    let mut tx_raw = [core::mem::MaybeUninit::<u32>::uninit(); TEXT_WORDS];
    let (tx_buf, any_text): (&[u8], bool) =
        if text_on { unsafe { text_dots(tvram, trow, (x0 + tsx) & 1023, tx_len, &mut tx_raw) } } else { (&[], false) };

    // Only the part of the buffer that is needed gets cleared.
    let mut sp_raw = [core::mem::MaybeUninit::<u32>::uninit(); 256];
    let sp_len = out.len().min(1024);
    let sp_buf: &mut [u8] = if sp_on && (sprites.count > 0 || bg_on) {
        unsafe {
            let ptr = sp_raw.as_mut_ptr() as *mut u8;
            core::ptr::write_bytes(ptr, 0, sp_len);
            core::slice::from_raw_parts_mut(ptr, sp_len)
        }
    } else {
        &mut []
    };
    let any_sprite = if sp_buf.is_empty() {
        false
    } else if bg_on {
        unsafe { raster_sprites_bg_volatile(sprites, pcg, y, x0, sp_buf) }
    } else {
        unsafe { raster_sprites_list_volatile(sprites, pcg, y, x0, sp_buf) }
    };

    if gr_on == 0 {
        // Both layers index the same half of the palette, and 0 is the
        // backdrop, so the front one simply wins where it is not 0.
        let pal: &[u16] = &pal565[256..];
        let text_first = layers.iter().find(|&&l| l != 2) == Some(&0);
        let (front, back): (&[u8], &[u8]) = match (any_text, any_sprite) {
            (true, true) if text_first => (tx_buf, sp_buf),
            (true, true) => (sp_buf, tx_buf),
            (true, false) => (tx_buf, &[]),
            (false, true) => (sp_buf, &[]),
            (false, false) => (&[], &[]),
        };
        // Lines are at most 1024 dots, the size of the two buffers.
        let n = front.len().min(out.len());
        let (head, tail) = out.split_at_mut(n);
        if back.is_empty() {
            for (px, &c) in head.iter_mut().zip(front) {
                *px = pal[c as usize];
            }
        } else {
            for ((px, &f), &b) in head.iter_mut().zip(front).zip(back) {
                *px = pal[if f != 0 { f } else { b } as usize];
            }
        }
        tail.fill(pal[0]);
        return;
    }

    let mut order = [0usize; 4];
    for (slot, o) in order.iter_mut().enumerate() {
        *o = ((vs.vc_r1 >> (slot * 2)) & 3) as usize;
    }

    if mode & 4 != 0 {
        if gr_on & 0x10 == 0 {
            for (xi, px) in out.iter_mut().enumerate() {
                let text_c = if any_text && xi < tx_len { tx_buf[xi] } else { 0 };
                let sp_c = if any_sprite && xi < sp_len { sp_buf[xi] } else { 0 };
                *px = compose_layers_rgb565(layers, pal565, text_c, sp_c, None);
            }
            return;
        }
        let sx = (vs.crtc_regs[12] & 0x3FF) as u32;
        let sy = (vs.crtc_regs[13] & 0x3FF) as u32;
        let gy = (y + sy) & 1023;
        let row_base = ((gy & 511) * 512) as usize;
        let gy_plane = (gy >> 9) << 1;
        for (xi, px) in out.iter_mut().enumerate() {
            let gx = (xi as u32 + x0 + sx) & 1023;
            let p = (gx >> 9) | gy_plane;
            let idx = (row_base + (gx & 511) as usize) & 0x3FFFF;
            let byte_off = (((p >> 1) as usize) << 18) + idx;
            let v = (unsafe { gvram.add(byte_off).read_volatile() } >> ((p & 1) * 4)) & 0xF;
            let gr = if v != 0 { Some(pal565[v as usize]) } else { None };
            let text_c = if any_text && xi < tx_len { tx_buf[xi] } else { 0 };
            let sp_c = if any_sprite && xi < sp_len { sp_buf[xi] } else { 0 };
            *px = compose_layers_rgb565(layers, pal565, text_c, sp_c, gr);
        }
        return;
    }

    match mode & 3 {
        0 => {
            let mut pages = [(0u32, 0usize, 0u32); 4];
            let mut n_pages = 0usize;
            for &p in order.iter() {
                if gr_on & (1 << p) != 0 {
                    let sx = (vs.crtc_regs[12 + 2 * p] & 0x3FF) as u32;
                    let sy = (vs.crtc_regs[13 + 2 * p] & 0x3FF) as u32;
                    let row_base = (((y + sy) & 511) * 512) as usize;
                    pages[n_pages] = (sx, ((p >> 1) << 18) + row_base, ((p & 1) * 4) as u32);
                    n_pages += 1;
                }
            }
            for (xi, px) in out.iter_mut().enumerate() {
                let x = xi as u32 + x0;
                let mut gr = None;
                for &(sx, plane_row, shift) in &pages[..n_pages] {
                    let gx = (x + sx) & 511;
                    let v = (unsafe { gvram.add(plane_row + gx as usize).read_volatile() } >> shift) & 0xF;
                    if v != 0 {
                        gr = Some(pal565[v as usize]);
                        break;
                    }
                }
                let text_c = if any_text && xi < tx_len { tx_buf[xi] } else { 0 };
                let sp_c = if any_sprite && xi < sp_len { sp_buf[xi] } else { 0 };
                *px = compose_layers_rgb565(layers, pal565, text_c, sp_c, gr);
            }
        }
        1 => {
            // Planar 256-color: page 0 is at 0x00000..0x40000, page 1 at 0x40000..0x80000.
            // Each pixel is a single u8 read (2x fewer PSRAM cache lines than interleaved u16).
            let mut pages = [(0u32, 0usize); 2];
            let mut n_pages = 0usize;
            for &p in order.iter().take(2) {
                let p = p & 1;
                if gr_on & (3 << (p * 2)) != 0 {
                    let sx = (vs.crtc_regs[12 + 4 * p] & 0x3FF) as u32;
                    let sy = (vs.crtc_regs[13 + 4 * p] & 0x3FF) as u32;
                    let row_base = (((y + sy) & 511) * 512) as usize;
                    pages[n_pages] = (sx, (p << 18) + row_base);
                    n_pages += 1;
                }
            }
            let bg = pal565[256];
            if n_pages == 2 {
                let (sx0, base0) = pages[0];
                let (sx1, base1) = pages[1];
                if !any_text && !any_sprite {
                    unsafe { render_gv256_2page_nosp(gvram, pal565, base0, sx0, base1, sx1, x0, out) };
                } else if layers[2] == 2 && !any_text && any_sprite {
                    unsafe { render_gv256_2page_sp(gvram, pal565, sp_buf, base0, sx0, base1, sx1, x0, out) };
                } else if layers[2] == 2 {
                    for (xi, px) in out.iter_mut().enumerate() {
                        let text_c = if any_text && xi < tx_len { tx_buf[xi] } else { 0 };
                        let sp_c = if any_sprite && xi < sp_len { sp_buf[xi] } else { 0 };
                        if let Some(c) = front_non_graphic(layers, pal565, text_c, sp_c) {
                            *px = c;
                            continue;
                        }
                        let x = xi as u32 + x0;
                        let v0 = unsafe { gvram.add(base0 + ((x + sx0) & 511) as usize).read_volatile() };
                        if v0 != 0 {
                            *px = pal565[v0 as usize];
                        } else {
                            let v1 = unsafe { gvram.add(base1 + ((x + sx1) & 511) as usize).read_volatile() };
                            *px = if v1 != 0 { pal565[v1 as usize] } else { bg };
                        }
                    }
                } else {
                    for (xi, px) in out.iter_mut().enumerate() {
                        let x = xi as u32 + x0;
                        let v0 = unsafe { gvram.add(base0 + ((x + sx0) & 511) as usize).read_volatile() };
                        let gr = if v0 != 0 {
                            Some(pal565[v0 as usize])
                        } else {
                            let v1 = unsafe { gvram.add(base1 + ((x + sx1) & 511) as usize).read_volatile() };
                            if v1 != 0 { Some(pal565[v1 as usize]) } else { None }
                        };
                        let text_c = if any_text && xi < tx_len { tx_buf[xi] } else { 0 };
                        let sp_c = if any_sprite && xi < sp_len { sp_buf[xi] } else { 0 };
                        *px = compose_layers_rgb565(layers, pal565, text_c, sp_c, gr);
                    }
                }
            } else if n_pages == 1 && layers == [1, 2, 0] {
                let (sx, base) = pages[0];
                let sprites = if any_sprite { &*sp_buf } else { &[] };
                let text = if any_text { tx_buf } else { &[] };
                unsafe { render_gv256_1page_between(gvram.add(base), sx, pal565, sprites, text, x0, out) };
            } else if n_pages == 1 && !any_text && !any_sprite {
                let (sx, base) = pages[0];
                for (xi, px) in out.iter_mut().enumerate() {
                    let v = unsafe { gvram.add(base + ((xi as u32 + x0 + sx) & 511) as usize).read_volatile() };
                    *px = if v != 0 { pal565[v as usize] } else { bg };
                }
            } else if n_pages == 1 && layers[2] == 2 && !any_text && any_sprite {
                let (sx, base) = pages[0];
                for (xi, px) in out.iter_mut().enumerate() {
                    if xi < sp_len {
                        let sp_c = sp_buf[xi];
                        if sp_c != 0 {
                            *px = pal565[256 + sp_c as usize];
                            continue;
                        }
                    }
                    let v = unsafe { gvram.add(base + ((xi as u32 + x0 + sx) & 511) as usize).read_volatile() };
                    *px = if v != 0 { pal565[v as usize] } else { bg };
                }
            } else if layers[2] == 2 && (any_text || any_sprite) {
                for (xi, px) in out.iter_mut().enumerate() {
                    let text_c = if any_text && xi < tx_len { tx_buf[xi] } else { 0 };
                    let sp_c = if any_sprite && xi < sp_len { sp_buf[xi] } else { 0 };
                    if let Some(c) = front_non_graphic(layers, pal565, text_c, sp_c) {
                        *px = c;
                        continue;
                    }
                    let x = xi as u32 + x0;
                    let mut gr = bg;
                    for &(sx, base) in &pages[..n_pages] {
                        let v = unsafe { gvram.add(base + ((x + sx) & 511) as usize).read_volatile() };
                        if v != 0 {
                            gr = pal565[v as usize];
                            break;
                        }
                    }
                    *px = gr;
                }
            } else {
                for (xi, px) in out.iter_mut().enumerate() {
                    let x = xi as u32 + x0;
                    let mut gr = None;
                    for &(sx, base) in &pages[..n_pages] {
                        let v = unsafe { gvram.add(base + ((x + sx) & 511) as usize).read_volatile() };
                        if v != 0 {
                            gr = Some(pal565[v as usize]);
                            break;
                        }
                    }
                    let text_c = if any_text && xi < tx_len { tx_buf[xi] } else { 0 };
                    let sp_c = if any_sprite && xi < sp_len { sp_buf[xi] } else { 0 };
                    *px = compose_layers_rgb565(layers, pal565, text_c, sp_c, gr);
                }
            }
        }
        _ => {
            if gr_on & 0xF == 0 {
                for (xi, px) in out.iter_mut().enumerate() {
                    let text_c = if any_text && xi < tx_len { tx_buf[xi] } else { 0 };
                    let sp_c = if any_sprite && xi < sp_len { sp_buf[xi] } else { 0 };
                    *px = compose_layers_rgb565(layers, pal565, text_c, sp_c, None);
                }
                return;
            }
            let sx = (vs.crtc_regs[12] & 0x3FF) as u32;
            let sy = (vs.crtc_regs[13] & 0x3FF) as u32;
            let row_base = (((y + sy) & 511) * 512) as usize;
            for (xi, px) in out.iter_mut().enumerate() {
                let gx = (xi as u32 + x0 + sx) & 511;
                let idx = (row_base + gx as usize) & 0x3FFFF;
                let lo = unsafe { gvram.add(idx).read_volatile() } as u16;
                let hi = unsafe { gvram.add(0x40000 + idx).read_volatile() } as u16;
                let v = lo | (hi << 8);
                let gr = if v != 0 { Some(x68_to_rgb565(v)) } else { None };
                let text_c = if any_text && xi < tx_len { tx_buf[xi] } else { 0 };
                let sp_c = if any_sprite && xi < sp_len { sp_buf[xi] } else { 0 };
                *px = compose_layers_rgb565(layers, pal565, text_c, sp_c, gr);
            }
        }
    }
}

/// Words that [`text_dots`] needs for a line of 1024 dots.
const TEXT_WORDS: usize = (1024 + 64) / 4;

/// Four dots of one text plane: a byte each, the leftmost (bit 3) first.
static FOUR_DOTS: [u32; 16] = {
    let mut t = [0; 16];
    let mut n = 0;
    while n < 16 {
        t[n] = u32::from_ne_bytes([(n >> 3 & 1) as u8, (n >> 2 & 1) as u8, (n >> 1 & 1) as u8, (n & 1) as u8]);
        n += 1;
    }
    t
};

/// Colour numbers of `len` (up to 1024) dots of the text screen, from dot
/// `x` on, in the line that starts at `row`. Returns them and whether there is
/// anything but 0.
///
/// # Safety
/// `tvram` must point to at least `0x80000` valid bytes, `row` must be a
/// multiple of 128 below `0x20000`.
#[inline(never)]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
unsafe fn text_dots(
    tvram: *const u8,
    row: usize,
    x: u32,
    len: usize,
    buf: &mut [core::mem::MaybeUninit<u32>; TEXT_WORDS],
) -> (&[u8], bool) {
    let aligned = (tvram as usize) & 3 == 0;
    let read = |o: usize| unsafe {
        let p = tvram.add(o) as *const u32;
        u32::from_le(if aligned { p.read_volatile() } else { p.read_unaligned() })
    };
    // Groups of 32 dots; the first one may begin before `x`.
    let lead = (x & 31) as usize;
    let groups = (lead + len + 31) / 32;
    let mut at = (x >> 5) as usize * 4;
    let mut any = 0;
    for out in buf.chunks_exact_mut(8).take(groups) {
        let o = row + (at & 127);
        at += 4;
        let (mut a, mut b, mut c, mut d) = (read(o), read(o + 0x20000), read(o + 0x40000), read(o + 0x60000));
        any |= a | b | c | d;
        if a | b | c | d == 0 {
            for w in out {
                w.write(0);
            }
            continue;
        }
        for w in out.chunks_exact_mut(2) {
            let dots = |sh: u32| {
                let four = |v: u32| FOUR_DOTS[(v >> sh & 15) as usize];
                four(a) | four(b) << 1 | four(c) << 2 | four(d) << 3
            };
            w[0].write(dots(4));
            w[1].write(dots(0));
            (a, b, c, d) = (a >> 8, b >> 8, c >> 8, d >> 8);
        }
    }
    // SAFETY: `groups` groups have been written.
    let dots = unsafe { core::slice::from_raw_parts((buf.as_ptr() as *const u8).add(lead), len) };
    (dots, any != 0)
}

/// 256 colours, one page (at `gvram`), between the sprites in front and the
/// text behind. `sprites` and `text` are empty or as long as `out`.
///
/// # Safety
/// `gvram` must point to at least 512 valid bytes.
#[inline(never)]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
unsafe fn render_gv256_1page_between(
    gvram: *const u8,
    sx: u32,
    pal565: &[u16; 512],
    sprites: &[u8],
    text: &[u8],
    x0: u32,
    out: &mut [u16],
) {
    let aligned = (gvram as usize) & 3 == 0;
    let len = out.len();
    let one = |xi: usize, px: &mut u16, v: u8| {
        let s = sprites.get(xi).copied().unwrap_or(0);
        *px = if s != 0 {
            pal565[256 + s as usize]
        } else if v != 0 {
            pal565[v as usize]
        } else {
            pal565[256 + text.get(xi).copied().unwrap_or(0) as usize]
        };
    };
    let mut xi = 0;
    while xi < len {
        let p = ((x0 + xi as u32 + sx) & 511) as usize;
        if !aligned || p & 3 != 0 || xi + 4 > len {
            one(xi, &mut out[xi], unsafe { gvram.add(p).read_volatile() });
            xi += 1;
            continue;
        }
        let g = unsafe { (gvram.add(p) as *const u32).read_volatile() };
        let v = g.to_ne_bytes();
        let s = match sprites.get(xi..xi + 4) {
            Some(s) => u32::from_ne_bytes([s[0], s[1], s[2], s[3]]),
            None => 0,
        };
        let px: &mut [u16; 4] = (&mut out[xi..xi + 4]).try_into().unwrap();
        if s == 0 && g.wrapping_sub(0x0101_0101) & !g & 0x8080_8080 == 0 {
            // Neither sprites nor holes.
            *px = [pal565[v[0] as usize], pal565[v[1] as usize], pal565[v[2] as usize], pal565[v[3] as usize]];
        } else if s | g == 0 {
            match text.get(xi..xi + 4) {
                Some(t) => {
                    let pal: &[u16] = &pal565[256..];
                    *px = [pal[t[0] as usize], pal[t[1] as usize], pal[t[2] as usize], pal[t[3] as usize]];
                }
                None => px.fill(pal565[256]),
            }
        } else {
            for k in 0..4 {
                one(xi + k, &mut px[k], v[k]);
            }
        }
        xi += 4;
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn render_gv256_2page_nosp(
    gvram: *const u8,
    pal565: &[u16; 512],
    base0: usize,
    sx0: u32,
    base1: usize,
    sx1: u32,
    x0: u32,
    out: &mut [u16],
) {
    let bg = pal565[256];
    let len = out.len();
    let aligned_ptr = ((gvram as usize) & 3) == 0;
    let mut xi = 0usize;
    while xi < len {
        let p0 = ((x0 + xi as u32 + sx0) & 511) as usize;
        let p1 = ((x0 + xi as u32 + sx1) & 511) as usize;
        let rem = (len - xi).min(512 - p0).min(512 - p1);
        if aligned_ptr && rem >= 4 && (p0 & 3) == 0 {
            let p1_aligned = (p1 & 3) == 0;
            let mut j = 0usize;
            while j + 4 <= rem {
                let w0 = unsafe { (gvram.add(base0 + p0 + j) as *const u32).read_volatile() };
                let has_zero0 = (w0.wrapping_sub(0x0101_0101) & !w0 & 0x8080_8080) != 0;
                if !has_zero0 {
                    let b0 = w0.to_ne_bytes();
                    out[xi + j] = pal565[b0[0] as usize];
                    out[xi + j + 1] = pal565[b0[1] as usize];
                    out[xi + j + 2] = pal565[b0[2] as usize];
                    out[xi + j + 3] = pal565[b0[3] as usize];
                } else if p1_aligned {
                    let w1 = unsafe { (gvram.add(base1 + p1 + j) as *const u32).read_volatile() };
                    if (w0 | w1) == 0 {
                        out[xi + j..xi + j + 4].fill(bg);
                    } else {
                        let b0 = w0.to_ne_bytes();
                        let b1 = w1.to_ne_bytes();
                        for k in 0..4 {
                            let c = if b0[k] != 0 { b0[k] } else { b1[k] };
                            out[xi + j + k] = if c != 0 { pal565[c as usize] } else { bg };
                        }
                    }
                } else {
                    let b0 = w0.to_ne_bytes();
                    for k in 0..4 {
                        let v0 = b0[k];
                        if v0 != 0 {
                            out[xi + j + k] = pal565[v0 as usize];
                        } else {
                            let v1 = unsafe { gvram.add(base1 + p1 + j + k).read_volatile() };
                            out[xi + j + k] = if v1 != 0 { pal565[v1 as usize] } else { bg };
                        }
                    }
                }
                j += 4;
            }
            xi += j;
            for k in j..rem {
                let v0 = unsafe { gvram.add(base0 + p0 + k).read_volatile() };
                if v0 != 0 {
                    out[xi] = pal565[v0 as usize];
                } else {
                    let v1 = unsafe { gvram.add(base1 + p1 + k).read_volatile() };
                    out[xi] = if v1 != 0 { pal565[v1 as usize] } else { bg };
                }
                xi += 1;
            }
        } else {
            let v0 = unsafe { gvram.add(base0 + p0).read_volatile() };
            if v0 != 0 {
                out[xi] = pal565[v0 as usize];
            } else {
                let v1 = unsafe { gvram.add(base1 + p1).read_volatile() };
                out[xi] = if v1 != 0 { pal565[v1 as usize] } else { bg };
            }
            xi += 1;
        }
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn render_gv256_2page_sp(
    gvram: *const u8,
    pal565: &[u16; 512],
    sp_buf: &[u8],
    base0: usize,
    sx0: u32,
    base1: usize,
    sx1: u32,
    x0: u32,
    out: &mut [u16],
) {
    let bg = pal565[256];
    let len = out.len();
    let sp_len = sp_buf.len();
    let aligned_ptr = ((gvram as usize) & 3) == 0;
    let mut xi = 0usize;
    while xi < len {
        let p0 = ((x0 + xi as u32 + sx0) & 511) as usize;
        let p1 = ((x0 + xi as u32 + sx1) & 511) as usize;
        let rem = (len - xi).min(512 - p0).min(512 - p1);
        if aligned_ptr && rem >= 4 && (p0 & 3) == 0 && xi + rem <= sp_len {
            let p1_aligned = (p1 & 3) == 0;
            let mut j = 0usize;
            while j + 4 <= rem {
                let idx = xi + j;
                let s0 = sp_buf[idx];
                let s1 = sp_buf[idx + 1];
                let s2 = sp_buf[idx + 2];
                let s3 = sp_buf[idx + 3];
                let sw = u32::from_ne_bytes([s0, s1, s2, s3]);
                let sp_has_zero = (sw.wrapping_sub(0x0101_0101) & !sw & 0x8080_8080) != 0;
                if !sp_has_zero {
                    out[idx] = pal565[256 + s0 as usize];
                    out[idx + 1] = pal565[256 + s1 as usize];
                    out[idx + 2] = pal565[256 + s2 as usize];
                    out[idx + 3] = pal565[256 + s3 as usize];
                    j += 4;
                    continue;
                }
                let w0 = unsafe { (gvram.add(base0 + p0 + j) as *const u32).read_volatile() };
                let has_zero0 = (w0.wrapping_sub(0x0101_0101) & !w0 & 0x8080_8080) != 0;
                if !has_zero0 {
                    let b0 = w0.to_ne_bytes();
                    let s = [s0, s1, s2, s3];
                    for k in 0..4 {
                        out[idx + k] = if s[k] != 0 {
                            pal565[256 + s[k] as usize]
                        } else {
                            pal565[b0[k] as usize]
                        };
                    }
                } else if p1_aligned {
                    let w1 = unsafe { (gvram.add(base1 + p1 + j) as *const u32).read_volatile() };
                    if (sw | w0 | w1) == 0 {
                        out[idx..idx + 4].fill(bg);
                    } else {
                        let s = [s0, s1, s2, s3];
                        let b0 = w0.to_ne_bytes();
                        let b1 = w1.to_ne_bytes();
                        for k in 0..4 {
                            out[idx + k] = if s[k] != 0 {
                                pal565[256 + s[k] as usize]
                            } else if b0[k] != 0 {
                                pal565[b0[k] as usize]
                            } else if b1[k] != 0 {
                                pal565[b1[k] as usize]
                            } else {
                                bg
                            };
                        }
                    }
                } else {
                    let s = [s0, s1, s2, s3];
                    let b0 = w0.to_ne_bytes();
                    for k in 0..4 {
                        out[idx + k] = if s[k] != 0 {
                            pal565[256 + s[k] as usize]
                        } else if b0[k] != 0 {
                            pal565[b0[k] as usize]
                        } else {
                            let v1 = unsafe { gvram.add(base1 + p1 + j + k).read_volatile() };
                            if v1 != 0 { pal565[v1 as usize] } else { bg }
                        };
                    }
                }
                j += 4;
            }
            xi += j;
            for k in j..rem {
                if xi < sp_len {
                    let sp_c = sp_buf[xi];
                    if sp_c != 0 {
                        out[xi] = pal565[256 + sp_c as usize];
                        xi += 1;
                        continue;
                    }
                }
                let v0 = unsafe { gvram.add(base0 + p0 + k).read_volatile() };
                if v0 != 0 {
                    out[xi] = pal565[v0 as usize];
                } else {
                    let v1 = unsafe { gvram.add(base1 + p1 + k).read_volatile() };
                    out[xi] = if v1 != 0 { pal565[v1 as usize] } else { bg };
                }
                xi += 1;
            }
        } else {
            if xi < sp_len {
                let sp_c = sp_buf[xi];
                if sp_c != 0 {
                    out[xi] = pal565[256 + sp_c as usize];
                    xi += 1;
                    continue;
                }
            }
            let v0 = unsafe { gvram.add(base0 + p0).read_volatile() };
            if v0 != 0 {
                out[xi] = pal565[v0 as usize];
            } else {
                let v1 = unsafe { gvram.add(base1 + p1).read_volatile() };
                out[xi] = if v1 != 0 { pal565[v1 as usize] } else { bg };
            }
            xi += 1;
        }
    }
}

/// Render `out.len()` dots of line `y`, starting at dot `x0`, using a
/// [`VideoState`] snapshot, a pre-converted RGB565 palette, and volatile reads
/// from raw VRAM pointers.
///
/// # Safety
/// `tvram` must point to at least `0x80000` valid bytes, `gvram` to at
/// least `0x80000` valid bytes (planar low/high), and `pcg` to at least
/// `0x8000` valid bytes for the duration of the call.
#[allow(clippy::too_many_arguments)]
pub unsafe fn render_span_volatile_pal565(
    vs: &VideoState,
    pal565: &[u16; 512],
    tvram: *const u8,
    gvram: *const u8,
    pcg: *const u8,
    y: u32,
    x0: u32,
    out: &mut [u16],
) {
    let sprites = SpriteList::from_state(vs, vs.band_for_line(y));
    unsafe { render_span_volatile_fast(vs, pal565, &sprites, tvram, gvram, pcg, y, x0, out) }
}

/// Render `out.len()` dots of line `y`, starting at dot `x0`, using a
/// [`VideoState`] snapshot and volatile reads from raw VRAM pointers so a
/// second core can read VRAM concurrently while the CPU core writes to it.
///
/// # Safety
/// `tvram` must point to at least `0x80000` valid bytes, `gvram` to at
/// least `0x80000` valid bytes (planar low/high), and `pcg` to at least
/// `0x8000` valid bytes for the duration of the call.
pub unsafe fn render_span_volatile(
    vs: &VideoState,
    tvram: *const u8,
    gvram: *const u8,
    pcg: *const u8,
    y: u32,
    x0: u32,
    out: &mut [u16],
) {
    let mut pal565 = [0u16; 512];
    palette_to_rgb565(&vs.vc_palette, &mut pal565);
    unsafe { render_span_volatile_pal565(vs, &pal565, tvram, gvram, pcg, y, x0, out) }
}

/// Render the whole visible screen.
pub fn render_frame(bus: &X68kBus, out: &mut Vec<u16>) -> (u32, u32) {
    let (w, h) = screen_size(bus);
    out.resize((w * h) as usize, 0);
    for y in 0..h {
        let line = &mut out[(y * w) as usize..((y + 1) * w) as usize];
        render_line(bus, y, line);
    }
    (w, h)
}

/// Read the text screen back as characters by matching each 8x16 cell of
/// the text planes against the 8x16 ANK glyphs in the CGROM. Cells that
/// match nothing are shown as '#', empty cells as ' '.
pub fn scrape_text(bus: &X68kBus, cols: usize, rows: usize) -> Vec<String> {
    let tv = &bus.mem.tvram;
    let cg = &bus.mem.cgrom;
    let ank = 0x3A800;
    let mut lines = vec![];
    for row in 0..rows {
        let mut s = String::new();
        for col in 0..cols {
            let mut cell = [0u8; 16];
            for (yy, c) in cell.iter_mut().enumerate() {
                let o = (row * 16 + yy) * 128 + col;
                *c = tv[o] | tv[0x20000 + o] | tv[0x40000 + o] | tv[0x60000 + o];
            }
            if cell.iter().all(|&b| b == 0) {
                s.push(' ');
                continue;
            }
            let mut found = None;
            for code in 0x20u32..0x7F {
                let g = &cg[ank + (code as usize) * 16..ank + (code as usize) * 16 + 16];
                if g == cell {
                    found = Some(code as u8 as char);
                    break;
                }
                // Inverted (cursor) cell.
                if g.iter().zip(cell.iter()).all(|(a, b)| !a == *b) {
                    found = Some(code as u8 as char);
                    break;
                }
            }
            s.push(found.unwrap_or(if cell.iter().all(|&b| b == 0xFF) { '_' } else { '#' }));
        }
        while s.ends_with(' ') {
            s.pop();
        }
        lines.push(s);
    }
    lines
}

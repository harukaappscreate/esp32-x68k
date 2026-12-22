//! Draws the X68000's screen in web/pad.html, from what the board sends (see
//! `x68k_frontend::scene`). Compiled to WebAssembly and put into the page by
//! tools/make_view.py.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! The page writes the data of a chunk to `input()` and calls `chunk`. `draw`
//! puts the picture (RGBA) at `pixels()`.

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use x68k_frontend::scene::Scene;

/// More than the longest chunk.
const INPUT: usize = 16384;
/// Dots of the largest screen (1024x1024).
const DOTS: usize = 1 << 20;

struct View {
    scene: Scene,
    input: Vec<u8>,
    picture: Vec<u16>,
    pixels: Vec<u32>,
}

static mut VIEW: Option<View> = None;

fn view() -> &'static mut View {
    // SAFETY: a page calls these functions one after the other.
    unsafe { &mut *core::ptr::addr_of_mut!(VIEW) }.get_or_insert_with(|| View {
        scene: Scene::new(),
        input: vec![0; INPUT],
        picture: Vec::with_capacity(DOTS),
        pixels: Vec::with_capacity(DOTS),
    })
}

#[no_mangle]
pub extern "C" fn input() -> *mut u8 {
    view().input.as_mut_ptr()
}

/// Take the `len` bytes at `input()`. 0: they make no sense.
#[no_mangle]
pub extern "C" fn chunk(kind: u32, len: usize) -> u32 {
    let v = view();
    v.input.get(..len).is_some_and(|data| v.scene.chunk(kind as u8, data)) as u32
}

/// Draw the picture. Returns its width * 65536 + height.
#[no_mangle]
pub extern "C" fn draw() -> u32 {
    let v = view();
    let (w, h) = v.scene.draw(&mut v.picture);
    v.pixels.clear();
    v.pixels.extend(v.picture.iter().map(|&c| {
        let (r, g, b) = (c as u32 >> 11, c as u32 >> 5 & 63, c as u32 & 31);
        0xFF00_0000 | (b << 3 | b >> 2) << 16 | (g << 2 | g >> 4) << 8 | (r << 3 | r >> 2)
    }));
    w << 16 | h
}

#[no_mangle]
pub extern "C" fn pixels() -> *const u32 {
    view().pixels.as_ptr()
}

#[cfg(target_arch = "wasm32")]
mod page {
    use core::alloc::{GlobalAlloc, Layout};
    use core::arch::wasm32;

    /// Everything is allocated once and kept, so nothing has to be freed.
    struct Once;

    static mut NEXT: usize = 0;
    static mut END: usize = 0;

    unsafe impl GlobalAlloc for Once {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            const PAGE: usize = 65536;
            unsafe {
                let at = NEXT.next_multiple_of(layout.align());
                if NEXT == 0 || at + layout.size() > END {
                    let pages = layout.size().div_ceil(PAGE) + 1;
                    let first = wasm32::memory_grow(0, pages);
                    if first == usize::MAX {
                        return core::ptr::null_mut();
                    }
                    END = (first + pages) * PAGE;
                    NEXT = first * PAGE + layout.size();
                    return (first * PAGE) as *mut u8;
                }
                NEXT = at + layout.size();
                at as *mut u8
            }
        }

        unsafe fn dealloc(&self, _: *mut u8, _: Layout) {}
    }

    #[global_allocator]
    static ALLOCATOR: Once = Once;

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo) -> ! {
        wasm32::unreachable()
    }
}

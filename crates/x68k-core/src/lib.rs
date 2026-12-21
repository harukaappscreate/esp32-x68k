//! Sharp X68000 emulation core.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! `no_std` + `alloc`. Everything that depends on the host (display, sound,
//! input, storage) stays outside: the host feeds key codes and disk images
//! in, and reads rendered lines out. See [`host`].
//!
//! Timing is event driven: devices report when their state will next change
//! and the CPU runs freely until then (see `bus::X68kBus::next_event`).

#![no_std]

extern crate alloc;

pub mod adpcm;
pub mod audio;
pub mod bus;
pub mod crtc;
pub mod disk;
pub mod dmac;
pub mod fdc;
pub mod host;
pub mod keyboard;
pub mod machine;
pub mod mfp;
pub mod misc;
pub mod opm;
pub mod render;
pub mod rtc;

pub use machine::{Config, Machine};
pub use rtc::DateTime;

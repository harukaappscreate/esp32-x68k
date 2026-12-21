//! Frontend logic shared by the hosts and testable on a PC: keyboard input
//! from a terminal, scaling of the X68000 screen to a small panel, and disk
//! images with a copy-on-write overlay.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

#![no_std]

extern crate alloc;

pub mod cowdisk;
pub mod scale;
pub mod terminal;

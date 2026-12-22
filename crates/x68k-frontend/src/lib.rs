//! Frontend logic shared by the hosts and testable on a PC: keyboard input
//! from a terminal, scaling of the X68000 screen to a small panel, disk
//! images with a copy-on-write overlay, the choice of the floppies, and what
//! the computer and the panel need of the picture.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

#![no_std]

extern crate alloc;

pub mod capture;
pub mod cowdisk;
pub mod floppies;
pub mod scale;
pub mod scene;
pub mod steady;
pub mod terminal;
pub mod tone;

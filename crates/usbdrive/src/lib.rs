//! The flash partition as a USB drive.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! - `cache`: keeps what the computer writes in RAM and stores it in flash
//!   sector by sector, later. Erasing flash is far slower than USB, and the
//!   computer writes the file table many times during one copy.
//! - `msc`: the USB side (mass storage class, Bulk-Only Transport, SCSI
//!   commands).
//! - `device`: the USB device around it (descriptors, control requests).
//! - `disk`: ties the cache to the USB side and decides when to store.
//!
//! None of them touches hardware, so all are tested on a PC.

#![no_std]

extern crate alloc;

pub mod cache;
pub mod device;
pub mod disk;
pub mod msc;

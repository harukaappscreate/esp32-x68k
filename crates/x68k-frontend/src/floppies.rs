//! Which files are floppy images, and which of them are in the drives.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::string::String;
use alloc::vec::Vec;

/// By name: `.XDF` or `.DIM`. Names that start with a dot are files that
/// macOS adds on its own.
pub fn is_floppy_name(name: &str) -> bool {
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    !name.starts_with('.') && ["xdf", "dim"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

/// The floppy images among `names`, in the order they are used.
pub fn sorted<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut v: Vec<String> = names.filter(|n| is_floppy_name(n)).map(String::from).collect();
    v.sort_by_cached_key(|n| n.to_uppercase());
    v
}

//! Reads an image made by tools/make_flashfs.py.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use flashfs::{File, Storage, Volume};
use std::process::Command;

struct Mem(Vec<u8>);
impl Storage for Mem {
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool {
        match self.0.get(offset as usize..offset as usize + buf.len()) {
            Some(s) => {
                buf.copy_from_slice(s);
                true
            }
            None => false,
        }
    }
}

#[test]
fn reads_files_written_by_the_tool() {
    let dir = std::env::temp_dir().join(format!("flashfs-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a: Vec<u8> = (0..100_000u32).map(|i| (i * 7 + 3) as u8).collect();
    let b: Vec<u8> = (0..5000u32).map(|i| (i ^ 0x5A) as u8).collect();
    std::fs::write(dir.join("FIRST.BIN"), &a).unwrap();
    std::fs::write(dir.join("SECOND.XDF"), &b).unwrap();
    let img = dir.join("fs.img");
    let tool = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/make_flashfs.py");
    let st = Command::new("python3")
        .arg(tool)
        .arg("--full")
        .arg("-o")
        .arg(&img)
        .arg(dir.join("FIRST.BIN"))
        .arg(dir.join("SECOND.XDF"))
        .status();
    let Ok(st) = st else {
        eprintln!("python3 not available, skipping");
        return;
    };
    assert!(st.success());
    let mut s = Mem(std::fs::read(&img).unwrap());
    let vol = Volume::mount(&mut s).unwrap();
    let list = vol.list(&mut s).unwrap();
    let names: Vec<_> = list.iter().map(|e| e.name.clone()).collect();
    assert_eq!(names, ["FIRST.BIN", "SECOND.XDF"]);
    for (name, data) in [("first.bin", &a), ("SECOND.XDF", &b)] {
        let e = vol.find(&mut s, name).unwrap().unwrap();
        let f = File::open(&vol, &mut s, &e).unwrap();
        assert_eq!(f.extents.len(), 1, "written contiguously");
        let mut buf = vec![0u8; data.len()];
        assert!(f.read_at(&mut s, 0, &mut buf));
        assert_eq!(&buf, data);
        let mut part = [0u8; 300];
        assert!(f.read_at(&mut s, 1000, &mut part));
        assert_eq!(&part[..], &data[1000..1300]);
        assert!(!f.read_at(&mut s, data.len() as u32 - 10, &mut part), "past the end");
    }
    std::fs::remove_dir_all(&dir).ok();
}

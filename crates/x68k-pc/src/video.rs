//! Writes what the emulator shows as an MP4 file, through the `ffmpeg`
//! program (which must be installed).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use std::io::Write;
use std::process::{Child, Command, Stdio};

/// Every screen mode is enlarged to this size by whole numbers (256x256,
/// 512x512, 768x512...), so that no dot is wider than its neighbour; ffmpeg
/// then makes a 4:3 picture of it, as on the X68000's monitor.
const W: usize = 1536;
const H: usize = 1024;
const FPS: u64 = 60;
/// Emulated clock.
const HZ: u64 = 10_000_000;

pub struct Video {
    encoder: Child,
    path: String,
    start: u64,
    written: u64,
    canvas: Vec<u8>,
}

impl Video {
    /// `start`: cycle count of the first picture.
    pub fn new(path: &str, start: u64) -> Video {
        let encoder = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24"])
            .args(["-s", &format!("{}x{}", W, H), "-r", &FPS.to_string(), "-i", "-"])
            .args(["-vf", "scale=1440:1080:flags=lanczos,format=yuv420p", "-c:v", "libx264", "-crf", "16"])
            .args(["-preset", "medium", "-movflags", "+faststart", &Self::silent(path)])
            .stdin(Stdio::piped())
            .spawn()
            .expect("--video needs ffmpeg");
        Video { encoder, path: path.into(), start, written: 0, canvas: vec![0; W * H * 3] }
    }

    fn silent(path: &str) -> String {
        format!("{}.silent.mp4", path)
    }

    /// Is a new picture due at this cycle count?
    pub fn due(&self, cycles: u64) -> bool {
        self.written * HZ <= (cycles - self.start) * FPS
    }

    /// Show `rgb` (`w` x `h`) until `cycles`.
    pub fn picture(&mut self, cycles: u64, w: usize, h: usize, rgb: &[u8]) {
        if w == 0 || h == 0 {
            return;
        }
        let (mut last, line) = (usize::MAX, W * 3);
        for y in 0..H {
            let sy = y * h / H;
            if sy == last {
                self.canvas.copy_within((y - 1) * line..y * line, y * line);
                continue;
            }
            last = sy;
            let src = &rgb[sy * w * 3..][..w * 3];
            for (x, dot) in self.canvas[y * line..][..line].chunks_exact_mut(3).enumerate() {
                let sx = x * w / W * 3;
                dot.copy_from_slice(&src[sx..sx + 3]);
            }
        }
        while self.due(cycles) {
            self.encoder.stdin.as_mut().unwrap().write_all(&self.canvas).expect("ffmpeg stopped");
            self.written += 1;
        }
    }

    /// Finish, with the sound in the WAV file `wav`.
    pub fn finish(mut self, wav: &str) {
        drop(self.encoder.stdin.take());
        assert!(self.encoder.wait().unwrap().success(), "ffmpeg failed");
        let silent = Self::silent(&self.path);
        let ok = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i", &silent, "-i", wav, "-c:v", "copy"])
            .args(["-c:a", "aac", "-b:a", "256k", "-shortest", "-movflags", "+faststart", &self.path])
            .status()
            .unwrap()
            .success();
        assert!(ok, "ffmpeg failed");
        std::fs::remove_file(silent).ok();
        eprintln!("wrote {} ({} pictures, {:.1} s)", self.path, self.written, self.written as f64 / FPS as f64);
    }
}

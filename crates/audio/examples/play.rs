//! Plays a file as BGM for 5 seconds, printing the position once a second, then fades out.
//!
//! `cargo run -p rgx-audio --example play -- <file> [volume] [pitch] [start_pos_secs]`

use std::sync::Arc;
use std::time::{Duration, Instant};

use rgx_audio::Audio;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: play <file> [volume] [pitch] [start_pos_secs]");
        std::process::exit(2);
    };
    let volume: u32 = args.next().and_then(|v| v.parse().ok()).unwrap_or(100);
    let pitch: u32 = args.next().and_then(|v| v.parse().ok()).unwrap_or(100);
    let pos: f64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let bytes: Arc<[u8]> = match std::fs::read(&path) {
        Ok(b) => b.into(),
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            std::process::exit(1);
        }
    };

    match rgx_audio::loops::ogg_loop_points(&bytes) {
        Some(lp) => println!("loop points: start={} length={:?} (frames)", lp.start, lp.length),
        None => println!("loop points: none (whole file loops)"),
    }
    let mut audio = Audio::new();
    println!("live: {}", audio.is_live());
    audio.bgm_play(&path, bytes, volume, pitch, pos);
    let start = Instant::now();
    for second in 1..=5u64 {
        while start.elapsed() < Duration::from_secs(second) {
            audio.update();
            std::thread::sleep(Duration::from_millis(16));
        }
        println!("t={:.2}s bgm_pos={:.3}", start.elapsed().as_secs_f64(), audio.bgm_pos());
    }
    audio.bgm_fade(1000);
    let fade_start = Instant::now();
    while fade_start.elapsed() < Duration::from_millis(1200) {
        audio.update();
        std::thread::sleep(Duration::from_millis(16));
    }
    println!("after fade: bgm_pos={:.3}", audio.bgm_pos());
}

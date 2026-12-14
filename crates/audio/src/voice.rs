//! A playing sound: a `rodio::Source` that reads a [`Pcm`], applies pitch (playback speed,
//! linear interpolation), volume, fades, looping and the ME hold, and reports its position.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use rodio::{ChannelCount, SampleRate, Source};

use crate::pcm::{Pcm, CHUNK_FRAMES};

/// Output frames between two polls of the command queue.
const BLOCK_FRAMES: u32 = 128;
/// Fade-in applied when a BGM resumes after an ME.
pub(crate) const RESUME_FADE_MS: u32 = 500;

/// Converts an RGSS volume (percent, 0..=100) to a linear amplitude factor.
pub fn volume_gain(volume: u32) -> f32 {
    volume.min(100) as f32 / 100.0
}

/// Converts an RGSS pitch (percent) to a playback-speed factor. Clamped to 10..=1000 %.
pub fn pitch_speed(pitch: u32) -> f64 {
    pitch.clamp(10, 1000) as f64 / 100.0
}

/// Linear gain envelope from `from` to `to` over `total` frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fade {
    pub from: f32,
    pub to: f32,
    pub total: u64,
    pub elapsed: u64,
}

impl Fade {
    pub fn new(from: f32, to: f32, total: u64) -> Fade {
        Fade { from, to, total, elapsed: 0 }
    }
    /// Current gain.
    pub fn gain(&self) -> f32 {
        if self.elapsed >= self.total {
            self.to
        } else {
            let t = self.elapsed as f32 / self.total as f32;
            self.from + (self.to - self.from) * t
        }
    }
    pub fn finished(&self) -> bool {
        self.elapsed >= self.total
    }
    pub fn advance(&mut self) {
        if self.elapsed < self.total {
            self.elapsed += 1;
        }
    }
}

/// Commands sent from [`crate::Audio`] to a playing voice.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Cmd {
    Volume(f32),
    Pitch(f64),
    /// Fade to silence over this many milliseconds, then stop.
    FadeOut(u32),
    Stop,
}

/// State shared between a voice and its controller.
#[derive(Default)]
pub(crate) struct Shared {
    pos_bits: AtomicU64,
    finished: AtomicBool,
}

impl Shared {
    pub fn pos(&self) -> f64 {
        f64::from_bits(self.pos_bits.load(Ordering::Relaxed))
    }
    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }
}

/// Controller-side handle of a voice.
pub(crate) struct Handle {
    tx: Sender<Cmd>,
    pub shared: Arc<Shared>,
}

impl Handle {
    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

/// Parameters for a new voice.
pub(crate) struct VoiceParams {
    pub volume: f32,
    pub speed: f64,
    pub start_secs: f64,
    pub looping: bool,
    /// While the value is non-zero (an ME is playing) the voice is silent and frozen.
    pub hold: Option<Arc<AtomicU64>>,
    /// On finish, `hold` is reset to 0 if it still holds this value.
    pub release: Option<(Arc<AtomicU64>, u64)>,
}

pub(crate) struct Voice {
    pcm: Arc<Pcm>,
    rx: Receiver<Cmd>,
    shared: Arc<Shared>,
    out_rate: u32,
    /// Source frames advanced per output frame at speed 1.0.
    base_step: f64,
    pos: f64,
    speed: f64,
    volume: f32,
    looping: bool,
    fade: Option<Fade>,
    stop_after_fade: bool,
    hold: Option<Arc<AtomicU64>>,
    held: bool,
    was_held: bool,
    release: Option<(Arc<AtomicU64>, u64)>,
    block_left: u32,
    right: Option<f32>,
    cache: Option<(usize, Arc<[i16]>)>,
    finished: bool,
}

impl Voice {
    pub fn new(pcm: Arc<Pcm>, out_rate: u32, p: VoiceParams) -> (Voice, Handle) {
        let (tx, rx) = std::sync::mpsc::channel();
        let shared = Arc::new(Shared::default());
        let out_rate = out_rate.max(1);
        let pos = (p.start_secs.max(0.0) * pcm.rate as f64).floor();
        shared.pos_bits.store((pos / pcm.rate as f64).to_bits(), Ordering::Relaxed);
        let voice = Voice {
            base_step: pcm.rate as f64 / out_rate as f64,
            pcm,
            rx,
            shared: Arc::clone(&shared),
            out_rate,
            pos,
            speed: p.speed,
            volume: p.volume,
            looping: p.looping,
            fade: None,
            stop_after_fade: false,
            hold: p.hold,
            held: false,
            was_held: false,
            release: p.release,
            block_left: 0,
            right: None,
            cache: None,
            finished: false,
        };
        (voice, Handle { tx, shared })
    }

    fn ms_to_frames(&self, ms: u32) -> u64 {
        ms as u64 * self.out_rate as u64 / 1000
    }

    fn finish(&mut self) {
        if !self.finished {
            self.finished = true;
            self.shared.finished.store(true, Ordering::Release);
            if let Some((hold, gen)) = self.release.take() {
                let _ = hold.compare_exchange(gen, 0, Ordering::AcqRel, Ordering::Acquire);
            }
        }
    }

    fn poll(&mut self) {
        while let Ok(cmd) = self.rx.try_recv() {
            match cmd {
                Cmd::Volume(v) => self.volume = v,
                Cmd::Pitch(s) => self.speed = s,
                Cmd::FadeOut(ms) => {
                    let from = self.fade.map_or(1.0, |f| f.gain());
                    self.fade = Some(Fade::new(from, 0.0, self.ms_to_frames(ms)));
                    self.stop_after_fade = true;
                }
                Cmd::Stop => self.finish(),
            }
        }
        if self.stop_after_fade && self.fade.is_some_and(|f| f.finished()) {
            self.finish();
        }
        let held = self.hold.as_ref().is_some_and(|h| h.load(Ordering::Acquire) != 0);
        if held {
            self.was_held = true;
        } else if self.was_held {
            self.was_held = false;
            if !self.stop_after_fade {
                self.fade = Some(Fade::new(0.0, 1.0, self.ms_to_frames(RESUME_FADE_MS)));
            }
        }
        self.held = held;
        let secs = self.pos / self.pcm.rate as f64;
        self.shared.pos_bits.store(secs.to_bits(), Ordering::Relaxed);
    }

    /// End of the playable region and where to jump back to, as known so far.
    /// `None` while the end is not yet known (still decoding).
    fn bounds(&self) -> Option<(f64, f64)> {
        let avail = self.pcm.frames();
        let total = if self.pcm.is_done() { Some(avail) } else { None };
        if !self.looping {
            return total.map(|t| (t as f64, 0.0));
        }
        let (start, end) = match self.pcm.loop_points {
            Some(lp) => match lp.length {
                Some(len) => {
                    let end = lp.start.saturating_add(len);
                    match total {
                        Some(t) if end > t => (lp.start, t),
                        Some(_) => (lp.start, end),
                        None if end <= avail => (lp.start, end),
                        None => return None,
                    }
                }
                None => (lp.start, total?),
            },
            None => (0, total?),
        };
        let start = if start < end { start } else { 0 };
        Some((end as f64, start as f64))
    }

    fn sample(&mut self, frame: u64) -> (f32, f32) {
        let ci = (frame / CHUNK_FRAMES as u64) as usize;
        let off = (frame % CHUNK_FRAMES as u64) as usize * 2;
        if self.cache.as_ref().map(|c| c.0) != Some(ci) {
            self.cache = self.pcm.chunk(ci).map(|c| (ci, c));
        }
        match &self.cache {
            Some((_, c)) if off + 1 < c.len() => {
                (c[off] as f32 / 32768.0, c[off + 1] as f32 / 32768.0)
            }
            _ => (0.0, 0.0),
        }
    }

    /// Produces one stereo output frame, or `None` once the sound has ended.
    fn frame(&mut self) -> Option<(f32, f32)> {
        if self.held {
            return Some((0.0, 0.0));
        }
        let bounds = self.bounds();
        if let Some((end, start)) = bounds {
            if self.pos >= end {
                if !self.looping || end <= start {
                    self.finish();
                    return None;
                }
                self.pos = start + (self.pos - end) % (end - start);
            }
        }
        let idx = self.pos as u64;
        if idx >= self.pcm.frames() {
            // Decoder has not caught up yet: stay silent without advancing.
            return Some((0.0, 0.0));
        }
        let mut next = idx + 1;
        if let Some((end, start)) = bounds {
            if self.looping && next as f64 >= end {
                next = start as u64;
            }
        }
        if next >= self.pcm.frames() {
            next = idx;
        }
        let frac = (self.pos - idx as f64) as f32;
        let a = self.sample(idx);
        let b = if next == idx { a } else { self.sample(next) };
        let mut gain = self.volume;
        if let Some(f) = &mut self.fade {
            gain *= f.gain();
            f.advance();
        }
        self.pos += self.base_step * self.speed;
        Some((
            (a.0 + (b.0 - a.0) * frac) * gain,
            (a.1 + (b.1 - a.1) * frac) * gain,
        ))
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.finish();
    }
}

impl Iterator for Voice {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if let Some(r) = self.right.take() {
            return Some(r);
        }
        if self.block_left == 0 {
            self.poll();
            self.block_left = BLOCK_FRAMES;
        }
        if self.finished {
            return None;
        }
        self.block_left -= 1;
        let (l, r) = self.frame()?;
        self.right = Some(r);
        Some(l)
    }
}

impl Source for Voice {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(2).expect("non-zero")
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(self.out_rate).expect("non-zero")
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loops::LoopPoints;

    fn ramp_pcm(frames: usize, rate: u32, lp: Option<LoopPoints>) -> Arc<Pcm> {
        let mut s = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (i % 30000) as i16;
            s.push(v);
            s.push(v);
        }
        Arc::new(Pcm::from_stereo(rate, &s, lp))
    }

    fn params(looping: bool, speed: f64) -> VoiceParams {
        VoiceParams { volume: 1.0, speed, start_secs: 0.0, looping, hold: None, release: None }
    }

    fn run(v: &mut Voice, frames: usize) -> usize {
        let mut n = 0;
        for _ in 0..frames * 2 {
            if v.next().is_none() {
                break;
            }
            n += 1;
        }
        n / 2
    }

    #[test]
    fn helpers() {
        assert_eq!(volume_gain(0), 0.0);
        assert_eq!(volume_gain(100), 1.0);
        assert_eq!(volume_gain(250), 1.0);
        assert!((volume_gain(50) - 0.5).abs() < 1e-6);
        assert_eq!(pitch_speed(100), 1.0);
        assert_eq!(pitch_speed(150), 1.5);
        assert_eq!(pitch_speed(0), 0.1);
        let mut f = Fade::new(1.0, 0.0, 4);
        let mut g = vec![];
        while !f.finished() {
            g.push(f.gain());
            f.advance();
        }
        assert_eq!(g, vec![1.0, 0.75, 0.5, 0.25]);
        assert_eq!(f.gain(), 0.0);
        assert!(Fade::new(0.0, 1.0, 0).finished());
    }

    #[test]
    fn plays_once_and_finishes() {
        let pcm = ramp_pcm(1000, 1000, None);
        let (mut v, h) = Voice::new(pcm, 1000, params(false, 1.0));
        assert_eq!(run(&mut v, 5000), 1000);
        assert!(h.shared.finished());
        assert!(v.next().is_none());
    }

    #[test]
    fn pitch_changes_speed() {
        let pcm = ramp_pcm(10_000, 1000, None);
        let (mut v, h) = Voice::new(Arc::clone(&pcm), 1000, params(false, 1.5));
        // Position is published at each block boundary: after 1025 frames, at frame 1024.
        run(&mut v, 1025);
        assert!((h.shared.pos() - 1.536).abs() < 1e-9, "pos {}", h.shared.pos());
        // Output-rate conversion: 1000 Hz source played at 2000 Hz output.
        let (mut v, h) = Voice::new(pcm, 2000, params(false, 1.0));
        run(&mut v, 2049);
        assert!((h.shared.pos() - 1.024).abs() < 1e-9, "pos {}", h.shared.pos());
    }

    #[test]
    fn loops_whole_file_and_loop_points() {
        let pcm = ramp_pcm(1000, 1000, None);
        let (mut v, h) = Voice::new(pcm, 1000, params(true, 1.0));
        run(&mut v, 2500 + BLOCK_FRAMES as usize);
        assert!(!h.shared.finished());
        assert!(h.shared.pos() < 1.0);

        let lp = LoopPoints { start: 200, length: Some(300) };
        let pcm = ramp_pcm(1000, 1000, Some(lp));
        let (mut v, h) = Voice::new(pcm, 1000, params(true, 1.0));
        // Collect left samples: after 500 frames the ramp jumps back to 200.
        let mut left = vec![];
        for _ in 0..1200 {
            left.push(v.next().unwrap());
            v.next();
        }
        let at = |i: usize| (left[i] * 32768.0).round() as i32;
        assert_eq!(at(499), 499);
        assert_eq!(at(500), 200);
        assert_eq!(at(800), 200);
        let _ = h;
    }

    #[test]
    fn start_offset_wraps_into_loop() {
        let lp = LoopPoints { start: 100, length: None };
        let pcm = ramp_pcm(1000, 1000, Some(lp));
        let mut p = params(true, 1.0);
        p.start_secs = 2.5; // frame 2500 -> 100 + (2500-1000) % 900 = 700
        let (mut v, _h) = Voice::new(pcm, 1000, p);
        let l = v.next().unwrap();
        assert_eq!((l * 32768.0).round() as i32, 700);
    }

    #[test]
    fn fade_out_stops() {
        let pcm = ramp_pcm(100_000, 1000, None);
        let (mut v, h) = Voice::new(pcm, 1000, params(true, 1.0));
        run(&mut v, 10);
        h.send(Cmd::FadeOut(100));
        let n = run(&mut v, 10_000);
        assert!(n <= 100 + 2 * BLOCK_FRAMES as usize, "played {n}");
        assert!(h.shared.finished());
    }

    #[test]
    fn hold_freezes_then_releases() {
        let pcm = ramp_pcm(100_000, 1000, None);
        let hold = Arc::new(AtomicU64::new(0));
        let mut p = params(true, 1.0);
        p.hold = Some(Arc::clone(&hold));
        let (mut bgm, bh) = Voice::new(Arc::clone(&pcm), 1000, p);
        run(&mut bgm, 1000);
        hold.store(7, Ordering::Release);
        let me_params = VoiceParams {
            release: Some((Arc::clone(&hold), 7)),
            ..params(false, 1.0)
        };
        let (mut me, mh) = Voice::new(ramp_pcm(500, 1000, None), 1000, me_params);
        run(&mut bgm, 300);
        let frozen = bh.shared.pos();
        run(&mut bgm, 1000);
        assert_eq!(bh.shared.pos(), frozen);
        run(&mut me, 10_000);
        assert!(mh.shared.finished());
        assert_eq!(hold.load(Ordering::Acquire), 0);
        // Resumes with a fade-in starting from silence.
        run(&mut bgm, BLOCK_FRAMES as usize);
        let first = bgm.next().unwrap();
        assert!(first.abs() < 0.1);
        run(&mut bgm, 1000);
        assert!(bh.shared.pos() > frozen + 0.5);
    }

    #[test]
    fn stop_command() {
        let pcm = ramp_pcm(100_000, 1000, None);
        let (mut v, h) = Voice::new(pcm, 1000, params(true, 1.0));
        h.send(Cmd::Stop);
        assert_eq!(run(&mut v, 100), 0);
        assert!(h.shared.finished());
    }
}

//! Audio playback behind the RGSS3 `Audio` module: BGM, BGS, ME and SE channels.
//!
//! Output goes through `rodio` (cpal) on a dedicated thread that owns the device stream.
//! Files are decoded (symphonia, via rodio's `Decoder`) into memory on a background thread
//! per sound; playback starts as soon as the first samples are available. Each playing
//! sound is a custom `rodio::Source` that implements pitch as playback speed, volume, fades,
//! RPG Maker `LOOPSTART`/`LOOPLENGTH` loop points and the ME/BGM hand-over, so no per-frame
//! tick is required ([`Audio::update`] only prunes finished sounds).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;

pub mod loops;
pub mod pcm;
mod voice;

pub use loops::LoopPoints;
pub use pcm::Pcm;
pub use voice::{pitch_speed, volume_gain, Fade};

use voice::{Cmd, Handle, Voice, VoiceParams};

/// Maximum number of simultaneously playing sound effects; the oldest is cut beyond this.
pub const MAX_SE: usize = 32;
/// Number of decoded BGM/BGS tracks kept in memory for quick replay.
const CACHE_ENTRIES: usize = 3;

/// The output device, owned by a dedicated thread (the cpal stream is not `Send`).
struct Backend {
    mixer: rodio::mixer::Mixer,
    rate: u32,
    shutdown: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Backend {
    fn open() -> Option<Backend> {
        let (ready_tx, ready_rx) = mpsc::channel();
        let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("rgx-audio-output".into())
            .spawn(move || match rodio::DeviceSinkBuilder::open_default_sink() {
                Ok(mut sink) => {
                    sink.log_on_drop(false);
                    let rate = sink.config().sample_rate().get();
                    let _ = ready_tx.send(Some((sink.mixer().clone(), rate)));
                    // Keep the stream alive until `Audio` is dropped.
                    let _ = shutdown_rx.recv();
                    drop(sink);
                }
                Err(e) => {
                    eprintln!("rgx-audio: no audio output ({e}); running silent");
                    let _ = ready_tx.send(None);
                }
            })
            .ok()?;
        match ready_rx.recv() {
            Ok(Some((mixer, rate))) => Some(Backend {
                mixer,
                rate,
                shutdown: Some(shutdown_tx),
                thread: Some(thread),
            }),
            _ => {
                let _ = thread.join();
                None
            }
        }
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        self.shutdown.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A sound currently owned by one of the channels.
struct Playing {
    key: String,
    handle: Handle,
    fading: bool,
}

impl Playing {
    fn active(&self) -> bool {
        !self.handle.shared.finished()
    }
}

/// The audio system. See the crate docs.
pub struct Audio {
    backend: Option<Backend>,
    bgm: Option<Playing>,
    bgs: Option<Playing>,
    me: Option<Playing>,
    ses: Vec<Handle>,
    /// Non-zero while an ME is playing: the generation number of that ME.
    me_hold: Arc<AtomicU64>,
    me_gen: u64,
    cache: VecDeque<(String, Arc<Pcm>)>,
}

impl Default for Audio {
    fn default() -> Self {
        Audio::new()
    }
}

impl Audio {
    /// Opens the default output device. Never fails: with no device, every call is a no-op
    /// and positions read as 0.
    pub fn new() -> Audio {
        Audio::with_backend(Backend::open())
    }

    /// An `Audio` that never touches a device.
    pub fn silent() -> Audio {
        Audio::with_backend(None)
    }

    fn with_backend(backend: Option<Backend>) -> Audio {
        Audio {
            backend,
            bgm: None,
            bgs: None,
            me: None,
            ses: Vec::new(),
            me_hold: Arc::new(AtomicU64::new(0)),
            me_gen: 0,
            cache: VecDeque::new(),
        }
    }

    /// True when a real output device is in use.
    pub fn is_live(&self) -> bool {
        self.backend.is_some()
    }

    /// Decoded data for a keyed track, from the cache or freshly started.
    fn cached_pcm(&mut self, key: &str, bytes: Arc<[u8]>) -> Option<Arc<Pcm>> {
        if let Some(i) = self.cache.iter().position(|(k, _)| k == key) {
            let entry = self.cache.remove(i)?;
            let pcm = Arc::clone(&entry.1);
            self.cache.push_back(entry);
            return Some(pcm);
        }
        let pcm = Pcm::start(bytes)?;
        if self.cache.len() >= CACHE_ENTRIES {
            self.cache.pop_front();
        }
        self.cache.push_back((key.to_string(), Arc::clone(&pcm)));
        Some(pcm)
    }

    fn spawn(&self, pcm: Arc<Pcm>, params: VoiceParams) -> Option<Handle> {
        let backend = self.backend.as_ref()?;
        let (voice, handle) = Voice::new(pcm, backend.rate, params);
        backend.mixer.add(voice);
        Some(handle)
    }

    fn stop_slot(slot: &mut Option<Playing>) {
        if let Some(p) = slot.take() {
            p.handle.send(Cmd::Stop);
        }
    }

    fn fade_slot(slot: &mut Option<Playing>, ms: u32) {
        if let Some(p) = slot {
            p.handle.send(Cmd::FadeOut(ms));
            p.fading = true;
        }
    }

    fn slot_pos(slot: &Option<Playing>) -> f64 {
        slot.as_ref().filter(|p| p.active()).map_or(0.0, |p| p.handle.shared.pos())
    }

    /// Shared implementation of `bgm_play` / `bgs_play`.
    fn play_looped(&mut self, is_bgm: bool, key: &str, bytes: Arc<[u8]>, volume: u32, pitch: u32, pos: f64) {
        if !self.is_live() {
            return;
        }
        let slot = if is_bgm { &mut self.bgm } else { &mut self.bgs };
        if let Some(p) = slot.as_ref() {
            if p.key == key && p.active() && !p.fading {
                p.handle.send(Cmd::Volume(volume_gain(volume)));
                p.handle.send(Cmd::Pitch(pitch_speed(pitch)));
                return;
            }
        }
        Self::stop_slot(slot);
        let Some(pcm) = self.cached_pcm(key, bytes) else { return };
        let params = VoiceParams {
            volume: volume_gain(volume),
            speed: pitch_speed(pitch),
            start_secs: if pos.is_finite() { pos } else { 0.0 },
            looping: true,
            hold: is_bgm.then(|| Arc::clone(&self.me_hold)),
            release: None,
        };
        let handle = self.spawn(pcm, params);
        let slot = if is_bgm { &mut self.bgm } else { &mut self.bgs };
        *slot = handle.map(|handle| Playing { key: key.to_string(), handle, fading: false });
    }

    /// volume 0..=100 (percent), pitch 50..=150 (percent playback speed; 100 = normal),
    /// pos = start offset in seconds. Loops forever. Replaces whatever BGM is playing.
    /// If the same `key` is already playing, only volume and pitch are updated and playback continues.
    pub fn bgm_play(&mut self, key: &str, bytes: Arc<[u8]>, volume: u32, pitch: u32, pos: f64) {
        self.play_looped(true, key, bytes, volume, pitch, pos);
    }

    pub fn bgm_stop(&mut self) {
        Self::stop_slot(&mut self.bgm);
    }

    /// Fades to silence over `ms` milliseconds, then stops.
    pub fn bgm_fade(&mut self, ms: u32) {
        Self::fade_slot(&mut self.bgm, ms);
    }

    /// Playback position in seconds of the current BGM (within the loop), 0.0 if none.
    pub fn bgm_pos(&self) -> f64 {
        Self::slot_pos(&self.bgm)
    }

    pub fn bgs_play(&mut self, key: &str, bytes: Arc<[u8]>, volume: u32, pitch: u32, pos: f64) {
        self.play_looped(false, key, bytes, volume, pitch, pos);
    }

    pub fn bgs_stop(&mut self) {
        Self::stop_slot(&mut self.bgs);
    }

    pub fn bgs_fade(&mut self, ms: u32) {
        Self::fade_slot(&mut self.bgs, ms);
    }

    pub fn bgs_pos(&self) -> f64 {
        Self::slot_pos(&self.bgs)
    }

    /// Plays once. While an ME plays, the BGM is paused; when the ME ends (or is stopped
    /// or finishes fading) the BGM resumes with a short fade-in.
    pub fn me_play(&mut self, bytes: Arc<[u8]>, volume: u32, pitch: u32) {
        if !self.is_live() {
            return;
        }
        let Some(pcm) = Pcm::start(bytes) else {
            self.me_stop();
            return;
        };
        self.me_gen += 1;
        let gen = self.me_gen;
        // Claim the hold before stopping the old ME so the BGM does not briefly resume.
        self.me_hold.store(gen, Ordering::Release);
        Self::stop_slot(&mut self.me);
        let params = VoiceParams {
            volume: volume_gain(volume),
            speed: pitch_speed(pitch),
            start_secs: 0.0,
            looping: false,
            hold: None,
            release: Some((Arc::clone(&self.me_hold), gen)),
        };
        match self.spawn(pcm, params) {
            Some(handle) => {
                self.me = Some(Playing { key: String::new(), handle, fading: false });
            }
            None => self.me_hold.store(0, Ordering::Release),
        }
    }

    pub fn me_stop(&mut self) {
        Self::stop_slot(&mut self.me);
        // Release the BGM at once rather than waiting for the audio thread.
        let gen = self.me_gen;
        let _ = self.me_hold.compare_exchange(gen, 0, Ordering::AcqRel, Ordering::Acquire);
    }

    pub fn me_fade(&mut self, ms: u32) {
        Self::fade_slot(&mut self.me, ms);
    }

    /// Plays once, overlapping other sound effects.
    pub fn se_play(&mut self, bytes: Arc<[u8]>, volume: u32, pitch: u32) {
        if !self.is_live() {
            return;
        }
        self.ses.retain(|h| !h.shared.finished());
        if self.ses.len() >= MAX_SE {
            let oldest = self.ses.remove(0);
            oldest.send(Cmd::Stop);
        }
        let Some(pcm) = Pcm::start(bytes) else { return };
        let params = VoiceParams {
            volume: volume_gain(volume),
            speed: pitch_speed(pitch),
            start_secs: 0.0,
            looping: false,
            hold: None,
            release: None,
        };
        if let Some(h) = self.spawn(pcm, params) {
            self.ses.push(h);
        }
    }

    pub fn se_stop(&mut self) {
        for h in self.ses.drain(..) {
            h.send(Cmd::Stop);
        }
    }

    /// Prunes finished sounds. Fades, loops and the ME/BGM hand-over run on the audio
    /// thread, so calling this is optional but keeps bookkeeping small.
    pub fn update(&mut self) {
        for slot in [&mut self.bgm, &mut self.bgs, &mut self.me] {
            if slot.as_ref().is_some_and(|p| !p.active()) {
                *slot = None;
            }
        }
        self.ses.retain(|h| !h.shared.finished());
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.bgm_stop();
        self.bgs_stop();
        self.me_stop();
        self.se_stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16-bit PCM WAV file with a sine wave.
    fn sine_wav(rate: u32, channels: u16, secs: f32, freq: f32) -> Vec<u8> {
        let frames = (rate as f32 * secs) as u32;
        let data_len = frames * channels as u32 * 2;
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data_len).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&channels.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
        w.extend_from_slice(&(channels * 2).to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..frames {
            let v = (i as f32 / rate as f32 * freq * std::f32::consts::TAU).sin() * 0.5;
            for _ in 0..channels {
                w.extend_from_slice(&((v * 32767.0) as i16).to_le_bytes());
            }
        }
        w
    }

    #[test]
    fn audio_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Audio>();
    }

    fn exercise(a: &mut Audio) {
        let wav: Arc<[u8]> = sine_wav(22050, 1, 0.2, 440.0).into();
        let junk: Arc<[u8]> = Arc::from(&b"not audio at all"[..]);
        a.update();
        a.bgm_play("a", Arc::clone(&wav), 80, 100, 0.0);
        a.bgm_play("a", Arc::clone(&wav), 50, 120, 0.0);
        a.bgm_play("bad", Arc::clone(&junk), 100, 100, 1.0);
        a.bgm_play("a", Arc::clone(&wav), 100, 100, 5.0);
        let _ = a.bgm_pos();
        a.bgm_fade(100);
        a.bgm_stop();
        a.bgs_play("b", Arc::clone(&wav), 100, 150, 0.0);
        let _ = a.bgs_pos();
        a.bgs_fade(0);
        a.bgs_stop();
        a.me_play(Arc::clone(&wav), 100, 100);
        a.me_play(Arc::clone(&junk), 100, 100);
        a.me_fade(50);
        a.me_stop();
        for _ in 0..(MAX_SE + 5) {
            a.se_play(Arc::clone(&wav), 100, 50);
        }
        assert!(a.ses.len() <= MAX_SE);
        a.se_play(Arc::clone(&junk), 100, 100);
        a.se_stop();
        a.update();
    }

    #[test]
    fn silent_backend_is_noop() {
        let mut a = Audio::silent();
        assert!(!a.is_live());
        exercise(&mut a);
        assert_eq!(a.bgm_pos(), 0.0);
        assert_eq!(a.bgs_pos(), 0.0);
    }

    #[test]
    fn default_device_never_panics() {
        // Live or silent depending on the machine; either way nothing may panic.
        let mut a = Audio::new();
        exercise(&mut a);
        if !a.is_live() {
            assert_eq!(a.bgm_pos(), 0.0);
        }
    }

    #[test]
    fn decodes_synthesised_wav() {
        let wav: Arc<[u8]> = sine_wav(22050, 1, 0.5, 440.0).into();
        let pcm = Pcm::decode(wav).unwrap();
        assert_eq!(pcm.rate, 22050);
        assert!(pcm.is_done());
        let frames = pcm.frames();
        assert!((frames as i64 - 11025).abs() <= 1, "frames {frames}");
        assert!((pcm.duration() - 0.5).abs() < 0.01);
        assert!(pcm.loop_points.is_none());
        // Peak amplitude ~0.5 on both (duplicated) channels.
        let c = pcm.chunk(0).unwrap();
        let peak = c.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!((15000..=17000).contains(&peak), "peak {peak}");
        assert_eq!(c[100], c[101]);

        let stereo: Arc<[u8]> = sine_wav(44100, 2, 0.25, 220.0).into();
        let pcm = Pcm::decode(stereo).unwrap();
        assert_eq!(pcm.rate, 44100);
        assert!((pcm.frames() as i64 - 11025).abs() <= 1);
    }

    #[test]
    fn background_decode_completes() {
        let wav: Arc<[u8]> = sine_wav(8000, 1, 2.0, 300.0).into();
        let pcm = Pcm::start(wav).unwrap();
        let t = std::time::Instant::now();
        while !pcm.is_done() && t.elapsed().as_secs() < 10 {
            std::thread::yield_now();
        }
        assert!(pcm.is_done());
        assert_eq!(pcm.frames(), 16000);
    }

    #[test]
    fn decode_errors_do_not_panic() {
        assert!(Pcm::decode(Arc::from(&b""[..])).is_err());
        assert!(Pcm::decode(Arc::from(&b"OggS garbage"[..])).is_err());
        assert!(Pcm::start(Arc::from(&b"RIFF garbage"[..])).is_none());
    }
}

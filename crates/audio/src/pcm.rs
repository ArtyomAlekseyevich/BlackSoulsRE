//! Decoded audio held in memory as interleaved stereo `i16`, filled progressively by a
//! background decoding thread so that playback can start before the whole file is decoded.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rodio::{Decoder, Source};

use crate::loops::{ogg_loop_points, LoopPoints};

/// Frames per storage chunk (power of two).
pub(crate) const CHUNK_FRAMES: usize = 4096;

/// A decoded (or still decoding) sound.
pub struct Pcm {
    /// Sample rate of the file, in Hz.
    pub rate: u32,
    /// Loop points read from the file's metadata.
    pub loop_points: Option<LoopPoints>,
    chunks: Mutex<Vec<Arc<[i16]>>>,
    frames: AtomicU64,
    done: AtomicBool,
}

/// Kind of container, sniffed from the first bytes.
fn format_hint(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"OggS") {
        "ogg"
    } else if bytes.starts_with(b"RIFF") {
        "wav"
    } else {
        "mp3"
    }
}

type ByteDecoder = Decoder<Cursor<Arc<[u8]>>>;

fn open_decoder(bytes: Arc<[u8]>) -> Result<ByteDecoder, String> {
    let hint = format_hint(&bytes);
    let len = bytes.len() as u64;
    Decoder::builder()
        .with_data(Cursor::new(bytes))
        .with_byte_len(len)
        .with_hint(hint)
        .build()
        .map_err(|e| e.to_string())
}

impl Pcm {
    fn empty(rate: u32, loop_points: Option<LoopPoints>) -> Pcm {
        Pcm {
            rate: rate.max(1),
            loop_points,
            chunks: Mutex::new(Vec::new()),
            frames: AtomicU64::new(0),
            done: AtomicBool::new(false),
        }
    }

    /// Builds a finished `Pcm` from interleaved stereo samples (used by tests).
    #[cfg(test)]
    pub(crate) fn from_stereo(rate: u32, samples: &[i16], loop_points: Option<LoopPoints>) -> Pcm {
        let pcm = Pcm::empty(rate, loop_points);
        for c in samples.chunks(CHUNK_FRAMES * 2) {
            pcm.push_chunk(c.into());
        }
        pcm.done.store(true, Ordering::Release);
        pcm
    }

    /// Probes `bytes` synchronously, then decodes the audio on a background thread.
    /// Returns `None` (after logging one line) if the data cannot be decoded.
    pub fn start(bytes: Arc<[u8]>) -> Option<Arc<Pcm>> {
        let loop_points = ogg_loop_points(&bytes);
        let decoder = match open_decoder(bytes) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("rgx-audio: cannot decode audio: {e}");
                return None;
            }
        };
        let pcm = Arc::new(Pcm::empty(decoder.sample_rate().get(), loop_points));
        let filler = Arc::clone(&pcm);
        let spawned = std::thread::Builder::new()
            .name("rgx-audio-decode".into())
            .spawn(move || filler.fill(decoder, &|| Arc::strong_count(&filler) == 1));
        if let Err(e) = spawned {
            eprintln!("rgx-audio: cannot spawn decoder thread: {e}");
            return None;
        }
        Some(pcm)
    }

    /// Decodes `bytes` completely on the calling thread.
    pub fn decode(bytes: Arc<[u8]>) -> Result<Pcm, String> {
        let loop_points = ogg_loop_points(&bytes);
        let decoder = open_decoder(bytes)?;
        let pcm = Pcm::empty(decoder.sample_rate().get(), loop_points);
        pcm.fill(decoder, &|| false);
        Ok(pcm)
    }

    fn push_chunk(&self, chunk: Arc<[i16]>) {
        let frames = (chunk.len() / 2) as u64;
        self.chunks.lock().unwrap_or_else(|e| e.into_inner()).push(chunk);
        self.frames.fetch_add(frames, Ordering::Release);
    }

    /// Pulls every sample out of `decoder`, storing stereo `i16` chunks as they fill.
    /// Stops early when `abandoned` reports that nobody needs the data any more.
    fn fill(&self, mut decoder: ByteDecoder, abandoned: &dyn Fn() -> bool) {
        let channels = decoder.channels().get() as usize;
        let mut buf: Vec<i16> = Vec::with_capacity(CHUNK_FRAMES * 2);
        let mut frame = [0f32; 2];
        let mut ch = 0usize;
        let to_i16 = |s: f32| (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        for s in decoder.by_ref() {
            if ch < 2 {
                frame[ch] = s;
            }
            ch += 1;
            if ch == channels {
                ch = 0;
                let right = if channels == 1 { frame[0] } else { frame[1] };
                buf.push(to_i16(frame[0]));
                buf.push(to_i16(right));
                if buf.len() == CHUNK_FRAMES * 2 {
                    self.push_chunk(std::mem::take(&mut buf).into());
                    buf.reserve(CHUNK_FRAMES * 2);
                    if abandoned() {
                        break;
                    }
                }
            }
        }
        if !buf.is_empty() {
            self.push_chunk(buf.into());
        }
        self.done.store(true, Ordering::Release);
    }

    /// Frames decoded so far.
    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Acquire)
    }

    /// True once decoding has finished (successfully or not).
    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// Returns the chunk with the given index, if decoded.
    pub(crate) fn chunk(&self, index: usize) -> Option<Arc<[i16]>> {
        self.chunks.lock().unwrap_or_else(|e| e.into_inner()).get(index).cloned()
    }

    /// Duration in seconds of what has been decoded so far.
    pub fn duration(&self) -> f64 {
        self.frames() as f64 / self.rate as f64
    }
}

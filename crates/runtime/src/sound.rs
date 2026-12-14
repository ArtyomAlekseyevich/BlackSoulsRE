//! Script-facing audio: resolves file names and forwards to the mixer.

use magnus::{function, prelude::*, Error, RModule, Ruby};
use rgx_audio::Audio;
use rgx_core::vfs::Context;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use crate::{vfs, with_host};

const AUDIO_EXTS: &[&str] = &["ogg", "wav", "mp3"];
/// Sound effects are small and replayed constantly, so their files are kept.
const CACHE_LIMIT: usize = 128;

struct State {
    audio: Audio,
    files: HashMap<String, Arc<[u8]>>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub fn start(mute: bool) {
    let audio = if mute { Audio::silent() } else { Audio::new() };
    if !mute {
        let state = if audio.is_live() { "output device open" } else { "no output device, running silent" };
        with_host(|h| h.log(&format!("audio: {state}")));
    }
    STATE.with(|s| *s.borrow_mut() = Some(State { audio, files: HashMap::new() }));
}

fn state<T: Default>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| s.borrow_mut().as_mut().map(f).unwrap_or_default())
}

fn load(s: &mut State, path: &str, keep: bool) -> Option<Arc<[u8]>> {
    if let Some(bytes) = s.files.get(path) {
        return Some(bytes.clone());
    }
    let Some(found) = vfs().resolve(path, AUDIO_EXTS, Context::default()) else {
        with_host(|h| h.log(&format!("audio file not found: {path}")));
        return None;
    };
    let bytes: Arc<[u8]> = vfs().read(&found).ok()?.into();
    if keep {
        if s.files.len() >= CACHE_LIMIT {
            s.files.clear();
        }
        s.files.insert(path.to_string(), bytes.clone());
    }
    Some(bytes)
}

/// Channels: 0 music, 1 background sound, 2 music effect, 3 sound effect.
fn audio_play(channel: u32, path: String, volume: f64, pitch: f64, pos: f64) {
    let (volume, pitch) = (volume.clamp(0.0, 100.0) as u32, pitch.max(1.0) as u32);
    state(|s| {
        let Some(bytes) = load(s, &path, channel == 3) else { return };
        match channel {
            0 => s.audio.bgm_play(&path, bytes, volume, pitch, pos),
            1 => s.audio.bgs_play(&path, bytes, volume, pitch, pos),
            2 => s.audio.me_play(bytes, volume, pitch),
            _ => s.audio.se_play(bytes, volume, pitch),
        }
    });
}

fn audio_stop(channel: u32) {
    state(|s| match channel {
        0 => s.audio.bgm_stop(),
        1 => s.audio.bgs_stop(),
        2 => s.audio.me_stop(),
        _ => s.audio.se_stop(),
    });
}

fn audio_fade(channel: u32, ms: f64) {
    let ms = ms.max(0.0) as u32;
    state(|s| match channel {
        0 => s.audio.bgm_fade(ms),
        1 => s.audio.bgs_fade(ms),
        2 => s.audio.me_fade(ms),
        _ => {}
    });
}

fn audio_pos(channel: u32) -> f64 {
    state(|s| match channel {
        0 => s.audio.bgm_pos(),
        1 => s.audio.bgs_pos(),
        _ => 0.0,
    })
}

fn audio_update() {
    state(|s| s.audio.update());
}

pub fn define(_ruby: &Ruby, m: RModule) -> Result<(), Error> {
    m.define_singleton_method("audio_play", function!(audio_play, 5))?;
    m.define_singleton_method("audio_stop", function!(audio_stop, 1))?;
    m.define_singleton_method("audio_fade", function!(audio_fade, 2))?;
    m.define_singleton_method("audio_pos", function!(audio_pos, 1))?;
    m.define_singleton_method("audio_update", function!(audio_update, 0))?;
    Ok(())
}

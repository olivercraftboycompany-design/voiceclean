//! # voiceclean
//!
//! Voice cleanup with **classical DSP only**: no neural networks, no trained
//! weights, no network calls. Removes steady noise (fans, heaters, hiss),
//! mains hum, and sudden sounds (pans clanging, pops, clicks, thuds), and
//! favours the main speaker.
//!
//! Pipeline: 80 Hz high-pass + gentle low-pass → adaptive 50/60 Hz hum
//! notches → STFT (Hann, ~32 ms, 75% overlap, weighted overlap-add) → MCRA
//! noise tracking → decision-directed a-priori SNR → MMSE log-spectral
//! amplitude gain → transient clamp with plosive protection → YIN pitch and
//! harmonic comb boost (any speaker) → optional voice lock (off by default)
//! → VAD-driven gate → voice enhancement (adaptive de-muffle EQ, late-reverb
//! suppression, speech AGC/compressor, peak limiter).
//!
//! ```no_run
//! use voiceclean::{clean, Options, Strength};
//! let noisy: Vec<f32> = vec![0.0; 48_000];          // mono samples in -1..1
//! let opts = Options::with_strength(Strength::Normal);
//! let cleaned = clean(&noisy, 48_000, &opts);
//! assert_eq!(cleaned.len(), noisy.len());
//! ```

mod engine;
mod enhance;
mod filters;
mod gain;
mod noise;
mod options;
mod pitch;
mod profile;

#[cfg(feature = "wav")]
mod wav;

#[cfg(not(target_arch = "wasm32"))]
pub mod capi;

#[cfg(target_arch = "wasm32")]
mod wasm;

pub use engine::Cleaner;
pub use filters::{zero_phase_prefilter, Biquad, HumDetector, HumReport, Prefilter};
pub use options::{Estimator, Options, Strength};
pub use pitch::Pitch;
pub use profile::VoiceProfile;

#[cfg(feature = "wav")]
pub use wav::{clean_file, read_wav, write_wav};

use std::fmt;

/// Library version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Errors returned by the library.
#[derive(Debug)]
pub enum Error {
    /// Sample rate outside 8 kHz–192 kHz.
    UnsupportedSampleRate(u32),
    /// Profile learning found too few voiced frames (count given).
    NotEnoughVoice(usize),
    /// Profile text could not be parsed.
    InvalidProfile(String),
    /// Bad option value.
    InvalidOption(String),
    /// File read/write problem.
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnsupportedSampleRate(r) => write!(f, "unsupported sample rate {r} Hz (use 8000–192000)"),
            Error::NotEnoughVoice(n) => {
                write!(f, "not enough clear voice to learn a profile ({n} voiced frames; record 3–5 s of just you talking)")
            }
            Error::InvalidProfile(m) => write!(f, "invalid voice profile: {m}"),
            Error::InvalidOption(m) => write!(f, "{m}"),
            Error::Io(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for Error {}

pub(crate) fn check_rate(sr: u32) -> Result<(), Error> {
    if (8_000..=192_000).contains(&sr) {
        Ok(())
    } else {
        Err(Error::UnsupportedSampleRate(sr))
    }
}

/// Clean a mono recording (offline, non-causal: uses look-ahead and
/// zero-phase filters for the best quality). Output has the same length and
/// alignment as the input.
///
/// If `sample_rate` is unsupported or `audio` is empty, the input is returned
/// unchanged; use [`try_clean`] to get an error instead.
pub fn clean(audio: &[f32], sample_rate: u32, opts: &Options) -> Vec<f32> {
    try_clean(audio, sample_rate, opts).unwrap_or_else(|_| audio.to_vec())
}

/// Like [`clean`] but reports an unsupported sample rate.
pub fn try_clean(audio: &[f32], sample_rate: u32, opts: &Options) -> Result<Vec<f32>, Error> {
    check_rate(sample_rate)?;
    if audio.is_empty() {
        return Ok(Vec::new());
    }
    Ok(engine::clean_offline(audio, sample_rate, opts))
}

/// Clean interleaved multi-channel audio; each channel is processed independently.
pub fn clean_interleaved(audio: &[f32], channels: usize, sample_rate: u32, opts: &Options) -> Vec<f32> {
    if channels <= 1 {
        return clean(audio, sample_rate, opts);
    }
    let frames = audio.len() / channels;
    let mut out = vec![0.0; frames * channels];
    for ch in 0..channels {
        let mono: Vec<f32> = (0..frames).map(|i| audio[i * channels + ch]).collect();
        let y = clean(&mono, sample_rate, opts);
        for i in 0..frames {
            out[i * channels + ch] = y[i];
        }
    }
    out
}

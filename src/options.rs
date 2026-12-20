//! User-facing options and the internal tuning table derived from them.

use crate::profile::VoiceProfile;
use std::fmt;
use std::str::FromStr;

/// How hard the cleaner works. Higher strength removes more noise but can
/// make the voice sound thinner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Strength {
    /// Light touch: about 12 dB max noise reduction.
    Gentle,
    /// Balanced default: about 18 dB.
    #[default]
    Normal,
    /// Aggressive: about 26 dB, plus stronger gating between words.
    Max,
}

impl FromStr for Strength {
    type Err = crate::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "gentle" | "low" | "light" | "0" => Ok(Strength::Gentle),
            "normal" | "medium" | "default" | "1" => Ok(Strength::Normal),
            "max" | "high" | "strong" | "2" => Ok(Strength::Max),
            other => Err(crate::Error::InvalidOption(format!(
                "unknown strength '{other}' (use gentle, normal or max)"
            ))),
        }
    }
}

impl fmt::Display for Strength {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Strength::Gentle => "gentle",
            Strength::Normal => "normal",
            Strength::Max => "max",
        })
    }
}

/// Spectral gain rule used by the noise reducer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Estimator {
    /// Ephraim–Malah MMSE log-spectral amplitude (default, fewer artifacts).
    #[default]
    LogMmse,
    /// Classic Wiener gain with decision-directed a-priori SNR.
    Wiener,
}

/// Options for [`crate::clean`] and [`crate::Cleaner`].
///
/// Every stage can be switched off, which is handy for A/B listening.
#[derive(Clone, Debug)]
pub struct Options {
    /// Overall aggressiveness.
    pub strength: Strength,
    /// Suppress sudden non-speech sounds (clangs, pops, clicks, thuds).
    pub transients: bool,
    /// Auto-detect 50/60 Hz mains hum and notch it plus harmonics.
    pub hum_removal: bool,
    /// 80 Hz high-pass + gentle low-pass in front of everything.
    pub highpass: bool,
    /// Stationary noise reduction (fans, heaters, hiss): MCRA + MMSE-LSA.
    pub noise_reduction: bool,
    /// Boost the voice's harmonics, trim energy between them.
    pub harmonic_boost: bool,
    /// Extra attenuation between words, driven by the voice activity detector.
    pub voice_gate: bool,
    /// Gain rule for the noise reducer.
    pub estimator: Estimator,
    /// Optional "lock to my voice" profile (see [`VoiceProfile::learn`]).
    /// **Off (None) by default**: every voice is kept and enhanced.
    pub voice_profile: Option<VoiceProfile>,
    /// Voice enhancement after denoising: adaptive de-muffle EQ, mild
    /// late-reverb suppression, speech AGC/compressor and a peak limiter.
    pub enhance: bool,
    /// How hard the de-muffle EQ and dereverb work, 0.0–1.0 (default 0.6).
    /// 0 keeps only AGC + limiter.
    pub demuffle_strength: f32,
    /// Look-ahead used by the streaming [`crate::Cleaner`], in milliseconds.
    /// More look-ahead protects speech plosives better but adds latency.
    /// [`crate::clean`] (offline) always uses at least 96 ms.
    pub lookahead_ms: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            strength: Strength::Normal,
            transients: true,
            hum_removal: true,
            highpass: true,
            noise_reduction: true,
            harmonic_boost: true,
            voice_gate: true,
            estimator: Estimator::LogMmse,
            voice_profile: None,
            enhance: true,
            demuffle_strength: 0.6,
            lookahead_ms: 24.0,
        }
    }
}

impl Options {
    /// Default options with the given strength.
    pub fn with_strength(strength: Strength) -> Self {
        Options { strength, ..Default::default() }
    }

    /// Denoising only (enhancement off): output level and tone stay as recorded.
    pub fn denoise_only() -> Self {
        Options { enhance: false, ..Default::default() }
    }

    /// Everything off: the output is the input, delayed. Useful for tests.
    pub fn passthrough() -> Self {
        Options {
            transients: false,
            hum_removal: false,
            highpass: false,
            noise_reduction: false,
            harmonic_boost: false,
            voice_gate: false,
            voice_profile: None,
            enhance: false,
            ..Default::default()
        }
    }
}

#[inline]
pub(crate) fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Internal tuning derived from [`Strength`].
#[derive(Clone, Debug)]
pub(crate) struct Params {
    pub gmin: f32,
    pub xi_min: f32,
    pub alpha_dd: f32,
    pub over_sub: f32,
    pub gate_floor: f32,
    pub transient_floor: f32,
    pub boost: f32,
    pub interharmonic: f32,
    pub lock_floor: f32,
    pub lock_frame: f32,
    pub event_max_ms: f32,
}

impl Params {
    pub fn new(s: Strength) -> Params {
        match s {
            Strength::Gentle => Params {
                gmin: db_to_lin(-12.0),
                xi_min: 10f32.powf(-15.0 / 10.0),
                alpha_dd: 0.98,
                over_sub: 1.0,
                gate_floor: db_to_lin(-6.0),
                transient_floor: db_to_lin(-14.0),
                boost: 0.3,
                interharmonic: 0.15,
                lock_floor: db_to_lin(-8.0),
                lock_frame: db_to_lin(-3.0),
                event_max_ms: 300.0,
            },
            Strength::Normal => Params {
                gmin: db_to_lin(-18.0),
                xi_min: 10f32.powf(-20.0 / 10.0),
                alpha_dd: 0.98,
                over_sub: 1.2,
                gate_floor: db_to_lin(-12.0),
                transient_floor: db_to_lin(-26.0),
                boost: 0.5,
                interharmonic: 0.3,
                lock_floor: db_to_lin(-14.0),
                lock_frame: db_to_lin(-6.0),
                event_max_ms: 450.0,
            },
            Strength::Max => Params {
                gmin: db_to_lin(-26.0),
                xi_min: 10f32.powf(-25.0 / 10.0),
                alpha_dd: 0.98,
                over_sub: 1.6,
                gate_floor: db_to_lin(-22.0),
                transient_floor: db_to_lin(-36.0),
                boost: 0.6,
                interharmonic: 0.45,
                lock_floor: db_to_lin(-22.0),
                lock_frame: db_to_lin(-12.0),
                event_max_ms: 600.0,
            },
        }
    }
}

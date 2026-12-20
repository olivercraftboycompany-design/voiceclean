//! "Lock to my voice": a small speaker profile learned from a few seconds of
//! the main speaker talking alone (pitch range + average spectral shape).
//!
//! It only uses classical features, so it can tell voices apart mainly by
//! pitch. Two people with similar pitch will not be separated, and talkers
//! who overlap in time can only be partially attenuated.

use crate::engine::analyze_voiced_frames;
use crate::Error;

/// Band edges (Hz) of the 16-band spectral envelope.
pub(crate) const N_BANDS: usize = 16;

pub(crate) fn band_edges() -> [f32; N_BANDS + 1] {
    let (lo, hi) = (150.0f32, 4000.0f32);
    let mut e = [0.0; N_BANDS + 1];
    for (i, item) in e.iter_mut().enumerate() {
        *item = lo * (hi / lo).powf(i as f32 / N_BANDS as f32);
    }
    e
}

/// Mean-removed band levels (dB) of a power spectrum.
pub(crate) fn band_shape(pow: &[f32], bin_hz: f32) -> [f32; N_BANDS] {
    let edges = band_edges();
    let mut out = [0.0f32; N_BANDS];
    let nb = pow.len();
    for b in 0..N_BANDS {
        let k0 = ((edges[b] / bin_hz).floor() as usize).min(nb - 1);
        let k1 = ((edges[b + 1] / bin_hz).ceil() as usize).clamp(k0 + 1, nb);
        let s: f32 = pow[k0..k1].iter().sum::<f32>() / (k1 - k0) as f32;
        out[b] = 10.0 * (s + 1e-20).log10();
    }
    let mean = out.iter().sum::<f32>() / N_BANDS as f32;
    for v in out.iter_mut() {
        *v -= mean;
    }
    out
}

/// A learned speaker profile.
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceProfile {
    /// Lowest accepted F0 (Hz), already widened by 15%.
    pub f0_low: f32,
    /// Highest accepted F0 (Hz), already widened by 15%.
    pub f0_high: f32,
    /// Median F0 of the calibration clip (Hz).
    pub f0_median: f32,
    /// Average spectral shape (16 log-spaced bands 150–4000 Hz, dB, mean removed).
    pub envelope: Vec<f32>,
    /// Envelope distance (dB RMS) above which a voiced frame is "someone else".
    pub envelope_threshold: f32,
}

fn percentile(sorted: &[f32], p: f32) -> f32 {
    let i = ((sorted.len() - 1) as f32 * p).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

impl VoiceProfile {
    /// Learn a profile from a clip of the main speaker talking alone
    /// (3–5 s recommended, at least ~0.3 s of voiced speech required).
    pub fn learn(audio: &[f32], sample_rate: u32) -> Result<VoiceProfile, Error> {
        crate::check_rate(sample_rate)?;
        let (f0s, shapes) = analyze_voiced_frames(audio, sample_rate);
        if f0s.len() < 30 {
            return Err(Error::NotEnoughVoice(f0s.len()));
        }
        let mut s = f0s.clone();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let lo = percentile(&s, 0.05) * 0.85;
        let hi = percentile(&s, 0.95) * 1.15;
        let med = percentile(&s, 0.5);
        let mut env = vec![0.0f32; N_BANDS];
        for sh in &shapes {
            for b in 0..N_BANDS {
                env[b] += sh[b];
            }
        }
        for v in env.iter_mut() {
            *v /= shapes.len() as f32;
        }
        let dists: Vec<f32> = shapes.iter().map(|sh| rms_dist(&env, sh)).collect();
        let m = dists.iter().sum::<f32>() / dists.len() as f32;
        let sd = (dists.iter().map(|d| (d - m) * (d - m)).sum::<f32>() / dists.len() as f32).sqrt();
        Ok(VoiceProfile { f0_low: lo, f0_high: hi, f0_median: med, envelope: env, envelope_threshold: (m + 2.5 * sd).max(5.0) })
    }

    /// Is this F0 inside the learned range?
    pub fn contains_f0(&self, f0: f32) -> bool {
        f0 >= self.f0_low && f0 <= self.f0_high
    }

    pub(crate) fn envelope_distance(&self, shape: &[f32; N_BANDS]) -> f32 {
        rms_dist(&self.envelope, shape)
    }

    /// Serialise to a small text format (one `key=value` per line).
    pub fn to_text(&self) -> String {
        let env: Vec<String> = self.envelope.iter().map(|v| format!("{v:.3}")).collect();
        format!(
            "voiceclean-profile v1\nf0_low={:.3}\nf0_high={:.3}\nf0_median={:.3}\nenvelope_threshold={:.3}\nenvelope={}\n",
            self.f0_low,
            self.f0_high,
            self.f0_median,
            self.envelope_threshold,
            env.join(",")
        )
    }

    /// Parse the format written by [`VoiceProfile::to_text`].
    pub fn from_text(text: &str) -> Result<VoiceProfile, Error> {
        let bad = |m: &str| Error::InvalidProfile(m.to_string());
        let mut lines = text.lines();
        if lines.next().map(|l| l.trim()) != Some("voiceclean-profile v1") {
            return Err(bad("missing 'voiceclean-profile v1' header"));
        }
        let (mut lo, mut hi, mut med, mut thr, mut env) = (None, None, None, None, None);
        for l in lines {
            let Some((k, v)) = l.split_once('=') else { continue };
            let num = |v: &str| v.trim().parse::<f32>().map_err(|_| bad(&format!("bad number in '{l}'")));
            match k.trim() {
                "f0_low" => lo = Some(num(v)?),
                "f0_high" => hi = Some(num(v)?),
                "f0_median" => med = Some(num(v)?),
                "envelope_threshold" => thr = Some(num(v)?),
                "envelope" => {
                    let e: Result<Vec<f32>, _> = v.split(',').map(num).collect();
                    env = Some(e?);
                }
                _ => {}
            }
        }
        let p = VoiceProfile {
            f0_low: lo.ok_or_else(|| bad("missing f0_low"))?,
            f0_high: hi.ok_or_else(|| bad("missing f0_high"))?,
            f0_median: med.ok_or_else(|| bad("missing f0_median"))?,
            envelope_threshold: thr.ok_or_else(|| bad("missing envelope_threshold"))?,
            envelope: env.ok_or_else(|| bad("missing envelope"))?,
        };
        if p.envelope.len() != N_BANDS || !(p.f0_low > 0.0 && p.f0_high > p.f0_low) {
            return Err(bad("inconsistent values"));
        }
        Ok(p)
    }
}

fn rms_dist(a: &[f32], b: &[f32]) -> f32 {
    let s: f32 = a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum();
    (s / a.len() as f32).sqrt()
}

//! Synthetic test signals and quality metrics (shared by the integration tests).
#![allow(dead_code)]

use std::f32::consts::PI;

/// Small deterministic RNG (xorshift64*), so tests need no extra crates.
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn u(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32) / (1u64 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.u()
    }
    pub fn gauss(&mut self) -> f32 {
        let u1 = self.u().max(1e-7);
        let u2 = self.u();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }
}

/// Vowel formants (F1, F2, F3) in Hz.
pub const VOWELS_A: [(f32, f32, f32); 5] =
    [(730.0, 1090.0, 2440.0), (270.0, 2290.0, 3010.0), (530.0, 1840.0, 2480.0), (300.0, 870.0, 2240.0), (640.0, 1190.0, 2390.0)];
pub const VOWELS_B: [(f32, f32, f32); 4] =
    [(850.0, 1220.0, 2810.0), (310.0, 2790.0, 3310.0), (610.0, 2330.0, 2990.0), (370.0, 950.0, 2670.0)];

/// A speech-like signal: syllables of harmonic voicing with a gliding,
/// vibrato'd F0 in [f0_lo, f0_hi], vowel formant envelopes, attack/decay,
/// pauses between words, and occasional fricative ("s") and plosive ("p") bursts.
/// Peak-normalised to 0.5.
pub fn speech(sr: u32, dur: f32, f0_lo: f32, f0_hi: f32, seed: u64, vowels: &[(f32, f32, f32)], start: f32) -> Vec<f32> {
    let srf = sr as f32;
    let n = (dur * srf) as usize;
    let mut y = vec![0.0f32; n];
    let mut r = Rng::new(seed);
    let mut t = start;
    let mut syl = 0;
    let hmax = (0.45 * srf).min(4500.0);
    while t < dur - 0.45 {
        let len = r.range(0.18, 0.36);
        let s0 = (t * srf) as usize;
        let l = (len * srf) as usize;
        // consonant before some syllables
        let c = r.u();
        if c < 0.2 {
            // fricative: high-passed noise, 70 ms, then voicing
            let fl = (0.07 * srf) as usize;
            let mut prev = 0.0;
            for i in 0..fl {
                if s0 + i >= n {
                    break;
                }
                let w = r.gauss();
                let hp = w - prev;
                prev = w;
                let env = (PI * i as f32 / fl as f32).sin();
                y[s0 + i] += 0.05 * hp * env;
            }
        } else if c < 0.35 {
            // plosive burst: 6 ms of broadband noise right before voicing
            let bl = (0.006 * srf) as usize;
            let off = (0.022 * srf) as usize;
            for i in 0..bl {
                let idx = s0 + i;
                if idx < n && i < off {
                    y[idx] += 0.12 * r.gauss() * (-(i as f32) / (bl as f32 * 0.4)).exp();
                }
            }
        }
        let v0 = s0 + if c < 0.2 { (0.06 * srf) as usize } else if c < 0.35 { (0.022 * srf) as usize } else { 0 };
        let (f1, f2, f3) = vowels[r.u().mul_add(vowels.len() as f32, 0.0) as usize % vowels.len()];
        let fa = r.range(f0_lo, f0_hi);
        let fb = r.range(f0_lo, f0_hi);
        let amp = r.range(0.6, 1.0);
        let mut phases = vec![r.range(0.0, 2.0 * PI); 64];
        for (m, p) in phases.iter_mut().enumerate() {
            *p += m as f32 * 1.3;
        }
        let att = (0.025 * srf) as usize;
        let rel = (0.05 * srf) as usize;
        for i in 0..l {
            let idx = v0 + i;
            if idx >= n {
                break;
            }
            let x = i as f32 / l as f32;
            let f0 = (fa + (fb - fa) * x) * (1.0 + 0.02 * (2.0 * PI * 5.0 * i as f32 / srf).sin());
            let env = if i < att {
                0.5 - 0.5 * (PI * i as f32 / att as f32).cos()
            } else if i + rel > l {
                0.5 - 0.5 * (PI * (l - i) as f32 / rel as f32).cos()
            } else {
                1.0
            };
            let mut s = 0.0;
            let mut m = 1;
            while (m as f32) * f0 < hmax && m < 64 {
                let f = m as f32 * f0;
                let a = 1.0 / (1.0 + ((f - f1) / 90.0).powi(2))
                    + 0.6 / (1.0 + ((f - f2) / 110.0).powi(2))
                    + 0.3 / (1.0 + ((f - f3) / 160.0).powi(2))
                    + 0.03;
                let tilt = 1.0 / (1.0 + f / 700.0);
                phases[m] += 2.0 * PI * f / srf;
                s += a * tilt * phases[m].sin();
                m += 1;
            }
            y[idx] += amp * env * s;
        }
        syl += 1;
        t += len + if syl % 5 == 0 { r.range(0.4, 0.6) } else { r.range(0.06, 0.22) };
    }
    normalize_peak(&mut y, 0.5);
    y
}

pub fn normalize_peak(x: &mut [f32], peak: f32) {
    let m = x.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    if m > 0.0 {
        for v in x.iter_mut() {
            *v *= peak / m;
        }
    }
}

pub fn power(x: &[f32]) -> f32 {
    x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32
}

/// Pink-ish noise (Paul Kellet's economy filter) + brown rumble, with slow
/// amplitude wobble: a fan / heater stand-in.
pub fn fan_noise(sr: u32, n: usize, seed: u64) -> Vec<f32> {
    let mut r = Rng::new(seed);
    let (mut b0, mut b1, mut b2, mut br) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    (0..n)
        .map(|i| {
            let w = r.gauss();
            b0 = 0.99765 * b0 + w * 0.099_046;
            b1 = 0.96300 * b1 + w * 0.296_516_4;
            b2 = 0.57000 * b2 + w * 1.052_691_3;
            let pink = b0 + b1 + b2 + w * 0.1848;
            br = 0.995 * br + 0.05 * w;
            let wob = 1.0 + 0.1 * (2.0 * PI * 0.3 * i as f32 / sr as f32).sin();
            wob * (0.25 * pink + 1.5 * br)
        })
        .collect()
}

/// Mains hum at `base` Hz with 6 harmonics.
pub fn hum(sr: u32, n: usize, base: f32) -> Vec<f32> {
    let amps = [1.0, 0.6, 0.45, 0.3, 0.2, 0.12];
    (0..n)
        .map(|i| {
            let t = i as f32 / sr as f32;
            amps.iter().enumerate().map(|(h, a)| a * (2.0 * PI * base * (h + 1) as f32 * t + h as f32).sin()).sum::<f32>()
        })
        .collect()
}

/// Impulsive household sounds: clicks, metal clangs (inharmonic ringing
/// partials), pops (popcorn) and footstep thuds, every 0.25–0.7 s.
pub fn impacts(sr: u32, n: usize, seed: u64) -> (Vec<f32>, Vec<usize>) {
    let srf = sr as f32;
    let mut r = Rng::new(seed);
    let mut y = vec![0.0f32; n];
    let mut onsets = Vec::new();
    let mut t = 0.2;
    while t < n as f32 / srf - 0.3 {
        let s0 = (t * srf) as usize;
        onsets.push(s0);
        let kind = (r.u() * 4.0) as u32;
        match kind {
            0 => {
                // click
                let sgn = if r.u() < 0.5 { -1.0 } else { 1.0 };
                for i in 0..(0.003 * srf) as usize {
                    if s0 + i < n {
                        y[s0 + i] += sgn * 0.9 * (-(i as f32) / (0.0004 * srf)).exp() * if i % 2 == 0 { 1.0 } else { -0.6 };
                    }
                }
            }
            1 => {
                // clang: inharmonic decaying partials
                let base = r.range(600.0, 1400.0);
                let parts = [(1.0, 1.0, 0.25), (2.76, 0.7, 0.18), (5.40, 0.5, 0.12), (8.93, 0.3, 0.08)];
                let len = (0.6 * srf) as usize;
                let amp = r.range(0.4, 0.7);
                for i in 0..len {
                    if s0 + i >= n {
                        break;
                    }
                    let tt = i as f32 / srf;
                    let mut s = 0.0;
                    for (ratio, a, tau) in parts {
                        let f = base * ratio;
                        if f < 0.45 * srf {
                            s += a * (-tt / tau).exp() * (2.0 * PI * f * tt).sin();
                        }
                    }
                    y[s0 + i] += amp * s / 1.5;
                }
            }
            2 => {
                // pop: short noise burst
                for i in 0..(0.012 * srf) as usize {
                    if s0 + i < n {
                        y[s0 + i] += 0.7 * r.gauss() * (-(i as f32) / (0.002 * srf)).exp();
                    }
                }
            }
            _ => {
                // thud: low damped sine + click
                let f = r.range(70.0, 120.0);
                for i in 0..(0.2 * srf) as usize {
                    if s0 + i < n {
                        let tt = i as f32 / srf;
                        y[s0 + i] += 0.8 * (-tt / 0.04).exp() * (2.0 * PI * f * tt).sin();
                    }
                }
                for i in 0..(0.002 * srf) as usize {
                    if s0 + i < n {
                        y[s0 + i] += 0.4 * r.gauss() * (-(i as f32) / (0.0005 * srf)).exp();
                    }
                }
            }
        }
        t += r.range(0.25, 0.7);
    }
    (y, onsets)
}

/// Scale `noise` so that speech/noise power ratio is `snr_db`, mix, and
/// scale everything so the mix peaks at <= 0.95. Returns (clean, mix).
pub fn mix(clean: &[f32], noise: &[f32], snr_db: f32) -> (Vec<f32>, Vec<f32>) {
    let ps = power(clean);
    let pn = power(noise).max(1e-20);
    let g = (ps / pn / 10f32.powf(snr_db / 10.0)).sqrt();
    let mut m: Vec<f32> = clean.iter().zip(noise).map(|(s, v)| s + g * v).collect();
    let peak = m.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    let k = if peak > 0.95 { 0.95 / peak } else { 1.0 };
    for v in m.iter_mut() {
        *v *= k;
    }
    (clean.iter().map(|v| v * k).collect(), m)
}

/// Global SNR (dB) of `est` against `reference`.
pub fn snr(reference: &[f32], est: &[f32]) -> f32 {
    let n = reference.len().min(est.len());
    let (mut s, mut e) = (0.0f64, 0.0f64);
    for i in 0..n {
        s += (reference[i] as f64).powi(2);
        e += (reference[i] as f64 - est[i] as f64).powi(2);
    }
    (10.0 * (s / e.max(1e-20)).log10()) as f32
}

/// Segmental SNR (dB): mean of per-20 ms-frame SNR clamped to [-10, 35],
/// over frames where the reference is active (within 40 dB of its loudest frame).
pub fn seg_snr(reference: &[f32], est: &[f32], sr: u32) -> f32 {
    let fl = (0.02 * sr as f32) as usize;
    let n = reference.len().min(est.len());
    let frames: Vec<(f64, f64)> = (0..n / fl)
        .map(|f| {
            let (mut s, mut e) = (0.0f64, 0.0f64);
            for i in f * fl..(f + 1) * fl {
                s += (reference[i] as f64).powi(2);
                e += (reference[i] as f64 - est[i] as f64).powi(2);
            }
            (s, e)
        })
        .collect();
    let maxs = frames.iter().map(|f| f.0).fold(0.0, f64::max);
    let act: Vec<f64> = frames
        .iter()
        .filter(|f| f.0 > maxs * 1e-4)
        .map(|f| (10.0 * (f.0 / f.1.max(1e-20)).log10()).clamp(-10.0, 35.0))
        .collect();
    (act.iter().sum::<f64>() / act.len().max(1) as f64) as f32
}

/// How much quieter (dB) the output is than the input where the reference is silent.
pub fn pause_reduction(reference: &[f32], input: &[f32], out: &[f32], sr: u32) -> f32 {
    let fl = (0.02 * sr as f32) as usize;
    let n = reference.len().min(out.len()).min(input.len());
    let maxs = (0..n / fl).map(|f| reference[f * fl..(f + 1) * fl].iter().map(|v| v * v).sum::<f32>()).fold(0.0, f32::max);
    let (mut pi, mut po) = (0.0f64, 0.0f64);
    for f in 0..n / fl {
        let e: f32 = reference[f * fl..(f + 1) * fl].iter().map(|v| v * v).sum();
        if e < maxs * 1e-6 {
            for i in f * fl..(f + 1) * fl {
                pi += (input[i] as f64).powi(2);
                po += (out[i] as f64).powi(2);
            }
        }
    }
    (10.0 * (pi.max(1e-20) / po.max(1e-20)).log10()) as f32
}

pub fn assert_sane(y: &[f32]) {
    assert!(y.iter().all(|v| v.is_finite()), "output has NaN/inf");
    let peak = y.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(peak <= 1.0, "output clips: peak {peak}");
}

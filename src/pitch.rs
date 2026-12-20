//! F0 (pitch) tracking with the YIN method (de Cheveigné & Kawahara, 2002).
//!
//! The YIN difference function d(τ) = Σ (x[j] − x[j+τ])² equals
//! 2·(r(0) − r(τ)) for the autocorrelation r. We get r(τ) by inverse FFT of
//! the frame's power spectrum (Wiener–Khinchin) *after subtracting the
//! current noise estimate* and restricting it to 60–2000 Hz, divide out the analysis
//! window's own autocorrelation, then apply YIN's cumulative-mean
//! normalisation, absolute threshold and parabolic interpolation.
//! This makes the tracker much more robust to fan/heater noise than
//! running YIN on the raw waveform, at the cost of one extra FFT per frame.

use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use std::sync::Arc;

/// Lowest and highest F0 searched (Hz).
pub const F0_MIN: f32 = 75.0;
pub const F0_MAX: f32 = 450.0;
const YIN_THRESHOLD: f32 = 0.2;
const VOICED_MAX_APERIODICITY: f32 = 0.35;

/// Pitch analysis of one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pitch {
    /// Fundamental frequency in Hz (0 when unvoiced).
    pub f0: f32,
    /// YIN's normalised difference at the chosen period (0 = perfectly periodic, ~1 = noise).
    pub aperiodicity: f32,
    /// 0..1, higher = more harmonic. `clamp(1 − 2·aperiodicity)`.
    pub harmonicity: f32,
    /// Voiced decision.
    pub voiced: bool,
}

pub(crate) struct PitchTracker {
    sr: f32,
    n: usize,
    fft: Arc<dyn Fft<f32>>,
    buf: Vec<Complex32>,
    scratch: Vec<Complex32>,
    rw: Vec<f32>,
    weight: Vec<f32>,
    tau_min: usize,
    tau_max: usize,
    d: Vec<f32>,
    prev_f0: f32,
}

impl PitchTracker {
    pub fn new(sr: f32, n: usize, window: &[f32]) -> PitchTracker {
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_inverse(n);
        let scratch = vec![Complex32::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        let tau_max = ((sr / F0_MIN).ceil() as usize).min(n / 2 - 2);
        let tau_min = ((sr / F0_MAX).floor() as usize).max(2);
        // normalised autocorrelation of the window
        let r0: f64 = window.iter().map(|&w| (w as f64) * (w as f64)).sum();
        let mut rw = vec![1.0f32; tau_max + 2];
        for (tau, item) in rw.iter_mut().enumerate().take(tau_max + 2) {
            let mut s = 0.0f64;
            for j in 0..n - tau {
                s += window[j] as f64 * window[j + tau] as f64;
            }
            *item = ((s / r0) as f32).max(1e-3);
        }
        let nb = n / 2 + 1;
        let bin_hz = sr / n as f32;
        let weight = (0..nb)
            .map(|k| {
                let f = k as f32 * bin_hz;
                if !(60.0..=2000.0).contains(&f) {
                    0.0
                } else if f > 1500.0 {
                    0.5 + 0.5 * (std::f32::consts::PI * (f - 1500.0) / 500.0).cos()
                } else {
                    1.0
                }
            })
            .collect();
        PitchTracker {
            sr,
            n,
            fft,
            buf: vec![Complex32::new(0.0, 0.0); n],
            scratch,
            rw,
            weight,
            tau_min,
            tau_max,
            d: vec![0.0; tau_max + 2],
            prev_f0: 0.0,
        }
    }

    /// Estimate pitch from a power spectrum (`n/2+1` bins) and an optional noise PSD.
    pub fn estimate(&mut self, pow: &[f32], noise: Option<&[f32]>) -> Pitch {
        let nb = self.n / 2 + 1;
        let mut total = 0.0f32;
        let (mut sig, mut nzs) = (0.0f32, 0.0f32);
        for k in 0..nb {
            let mut p = pow[k];
            if let Some(nz) = noise {
                if self.weight[k] > 0.0 {
                    sig += p;
                    nzs += nz[k];
                }
                p = (p - 1.5 * nz[k]).max(0.0);
            }
            let v = p * self.weight[k];
            total += v;
            self.buf[k] = Complex32::new(v, 0.0);
            if k > 0 && k < self.n - k {
                self.buf[self.n - k] = Complex32::new(v, 0.0);
            }
        }
        // a frame barely above the noise floor is never called voiced
        let snr_ok = noise.is_none() || sig > 2.0 * nzs;
        if total <= 1e-12 || !snr_ok {
            self.prev_f0 = 0.0;
            return Pitch { f0: 0.0, aperiodicity: 1.0, harmonicity: 0.0, voiced: false };
        }
        self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
        let r0 = self.buf[0].re.max(1e-20);
        // difference function from normalised autocorrelation
        self.d[0] = 0.0;
        for tau in 1..=self.tau_max + 1 {
            let rn = self.buf[tau].re / self.rw[tau];
            self.d[tau] = (r0 - rn).max(0.0);
        }
        // cumulative mean normalised difference
        let mut running = 0.0f32;
        for tau in 1..=self.tau_max + 1 {
            running += self.d[tau];
            self.d[tau] = if running > 0.0 { self.d[tau] * tau as f32 / running } else { 1.0 };
        }
        let dn = &self.d;
        let mut tau_sel = 0usize;
        let mut tau = self.tau_min;
        while tau <= self.tau_max {
            if dn[tau] < YIN_THRESHOLD {
                while tau < self.tau_max && dn[tau + 1] < dn[tau] {
                    tau += 1;
                }
                tau_sel = tau;
                break;
            }
            tau += 1;
        }
        if tau_sel == 0 {
            let mut best = f32::MAX;
            for t in self.tau_min..=self.tau_max {
                if dn[t] < best {
                    best = dn[t];
                    tau_sel = t;
                }
            }
        }
        let refine = |t: usize| -> (f32, f32) {
            let (a, b, c) = (dn[t - 1], dn[t], dn[t + 1]);
            let den = a - 2.0 * b + c;
            let off = if den.abs() > 1e-9 { (0.5 * (a - c) / den).clamp(-0.5, 0.5) } else { 0.0 };
            (t as f32 + off, b - 0.25 * (a - c) * off)
        };
        let (mut tf, mut ap) = refine(tau_sel);
        // octave-jump guard using the previous frame
        if self.prev_f0 > 0.0 {
            let f = self.sr / tf;
            for alt in [tau_sel * 2, tau_sel / 2] {
                if alt >= self.tau_min.max(1) && alt + 1 <= self.tau_max + 1 && alt >= 1 {
                    let (ta, aa) = refine(alt.max(1).min(self.tau_max));
                    let fa = self.sr / ta;
                    if (fa - self.prev_f0).abs() < 0.5 * (f - self.prev_f0).abs() && aa < ap + 0.1 {
                        tf = ta;
                        ap = aa;
                        break;
                    }
                }
            }
        }
        let ap = ap.clamp(0.0, 1.0);
        let f0 = self.sr / tf;
        let voiced = ap < VOICED_MAX_APERIODICITY && tau_sel > self.tau_min && tau_sel < self.tau_max;
        self.prev_f0 = if voiced { f0 } else { 0.0 };
        Pitch { f0: if voiced { f0 } else { 0.0 }, aperiodicity: ap, harmonicity: (1.0 - 2.0 * ap).clamp(0.0, 1.0), voiced }
    }
}

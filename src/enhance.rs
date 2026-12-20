//! Voice enhancement after denoising ("de-muffle"), classical DSP only.
//!
//! 1. **Adaptive EQ.** Measures the long-term spectrum of the (denoised)
//!    speech in 1/3-octave bands, only on speech frames, and pulls it toward
//!    a clear-speech target: flat to 500 Hz, −4.5 dB/octave above, with a
//!    +2.5 dB presence bump around 3 kHz. A muffled recording gets 2–6 kHz
//!    presence back; a boxy one gets 200–500 Hz trimmed. Boost is capped
//!    (+10 dB × strength), scaled per bin by the noise reducer's confidence
//!    (noise-dominated bins are never boosted) and faded out between words.
//! 2. **Late-reverb suppression** (Lebart et al. 2001): the late reverberant
//!    PSD is predicted from the spectrum ~50 ms earlier decayed by
//!    exp(−2·δ·T), δ = 3·ln10/T60. T60 is estimated online from the energy
//!    decay slope right after speech offsets. The gain floor is mild.
//! 3. **AGC + compressor** on speech level (target −20 dBFS RMS, ±12 dB,
//!    3:1 above −14 dBFS), updated only on speech so pauses aren't pumped up.
//! 4. **Peak limiter** at −1 dBFS on the output samples.

use rustfft::num_complex::Complex32;
use std::collections::VecDeque;

const EPS: f32 = 1e-20;
const AGC_TARGET_DB: f32 = -20.0;
const AGC_RANGE_DB: f32 = 12.0;
const COMP_THRESH_DB: f32 = -14.0;
const COMP_RATIO: f32 = 3.0;
const LIMIT: f32 = 0.891; // -1 dBFS

/// Clear-speech target level (dB, relative) at frequency f.
pub(crate) fn target_db(f: f32) -> f32 {
    let slope = if f <= 500.0 { 0.0 } else { -4.5 * (f / 500.0).log2() };
    let presence = 2.5 * (-0.5 * ((f / 3200.0).log2() / 0.6).powi(2)).exp();
    slope + presence
}

pub(crate) struct Enhancer {
    nb: usize,
    hop_s: f32,
    n: usize,
    strength: f32,
    bands: Vec<(usize, usize)>,
    target: Vec<f32>,
    ref_bands: Vec<usize>,
    bin_map: Vec<(usize, usize, f32)>,
    ltas: Vec<f32>,
    ltas_init: bool,
    eq_db: Vec<f32>,
    eq_lin: Vec<f32>,
    mix: f32,
    // reverb
    hist: VecDeque<Vec<f32>>,
    psm: Vec<f32>,
    nd: usize,
    t60: f32,
    decay: Vec<f32>,
    decay_floor: f32,
    in_decay: bool,
    was_speech: bool,
    k300: usize,
    k4k: usize,
    // agc / compressor
    speech_db: f32,
    speech_init: bool,
    agc_db: f32,
    comp_db: f32,
    // limiter
    lim_env: f32,
    lim_rel: f32,
}

impl Enhancer {
    pub fn new(sr: f32, n: usize, hop: usize, strength: f32) -> Enhancer {
        let nb = n / 2 + 1;
        let bin_hz = sr / n as f32;
        let fmax = (0.45 * sr).min(8000.0);
        let mut centers = Vec::new();
        let mut c = 100.0f32;
        while c * 2f32.powf(1.0 / 6.0) <= fmax {
            centers.push(c);
            c *= 2f32.powf(1.0 / 3.0);
        }
        let bands: Vec<(usize, usize)> = centers
            .iter()
            .map(|&c| {
                let lo = ((c / 2f32.powf(1.0 / 6.0)) / bin_hz).floor() as usize;
                let hi = ((c * 2f32.powf(1.0 / 6.0)) / bin_hz).ceil() as usize;
                (lo.min(nb - 1), hi.clamp(lo + 1, nb))
            })
            .collect();
        let target: Vec<f32> = centers.iter().map(|&c| target_db(c)).collect();
        let ref_bands: Vec<usize> = (0..centers.len()).filter(|&i| (400.0..=2000.0).contains(&centers[i])).collect();
        // bin -> (band below, band above, weight) in log frequency
        let bin_map = (0..nb)
            .map(|k| {
                let f = (k as f32 * bin_hz).max(1.0);
                if f <= centers[0] {
                    return (0, 0, 0.0);
                }
                let last = centers.len() - 1;
                if f >= centers[last] {
                    return (last, last, 0.0);
                }
                let i = centers.iter().rposition(|&c| c <= f).unwrap_or(0);
                let w = (f / centers[i]).log2() / (centers[i + 1] / centers[i]).log2();
                (i, i + 1, w)
            })
            .collect();
        let nd = ((0.05 / (hop as f32 / sr)).round() as usize).max(2);
        let nbands = centers.len();
        Enhancer {
            nb,
            hop_s: hop as f32 / sr,
            n,
            strength: strength.clamp(0.0, 1.0),
            bands,
            target,
            ref_bands,
            bin_map,
            ltas: vec![0.0; nbands],
            ltas_init: false,
            eq_db: vec![0.0; nbands],
            eq_lin: vec![1.0; nb],
            mix: 0.0,
            hist: VecDeque::with_capacity(nd + 1),
            psm: vec![0.0; nb],
            nd,
            t60: 0.3,
            decay: Vec::new(),
            decay_floor: 0.0,
            in_decay: false,
            was_speech: false,
            k300: ((300.0 / bin_hz) as usize).min(nb - 1),
            k4k: ((4000.0 / bin_hz) as usize).min(nb - 1),
            speech_db: AGC_TARGET_DB,
            speech_init: false,
            agc_db: 0.0,
            comp_db: 0.0,
            lim_env: 0.0,
            lim_rel: (-1.0 / (0.05 * sr)).exp(),
        }
    }

    pub fn set_strength(&mut self, s: f32) {
        self.strength = s.clamp(0.0, 1.0);
    }

    /// Mean-square level (dBFS) of the time signal behind a half spectrum.
    fn level_db(&self, pow_half: &[f32]) -> f32 {
        let nb = self.nb;
        let mut s = pow_half[0] + pow_half[nb - 1];
        for p in &pow_half[1..nb - 1] {
            s += 2.0 * p;
        }
        let ms = s / (self.n as f32 * self.n as f32 * 0.375);
        10.0 * (ms + EPS).log10()
    }

    fn band_powers(&self, pow: &[f32]) -> Vec<f32> {
        self.bands.iter().map(|&(lo, hi)| pow[lo..hi].iter().sum::<f32>() / (hi - lo) as f32).collect()
    }

    /// Start from offline estimates: long-term speech power spectrum and speech level.
    pub fn prime(&mut self, speech_pow: &[f32]) {
        self.ltas = self.band_powers(speech_pow);
        self.ltas_init = true;
        self.speech_db = self.level_db(speech_pow);
        self.speech_init = true;
        self.agc_db = (AGC_TARGET_DB - self.speech_db).clamp(-AGC_RANGE_DB, AGC_RANGE_DB);
        self.update_eq(1.0);
    }

    fn update_eq(&mut self, smooth: f32) {
        if !self.ltas_init {
            return;
        }
        let nbd = self.ltas.len();
        let ldb: Vec<f32> = self.ltas.iter().map(|p| 10.0 * (p + EPS).log10()).collect();
        let off = if self.ref_bands.is_empty() {
            0.0
        } else {
            self.ref_bands.iter().map(|&i| ldb[i] - self.target[i]).sum::<f32>() / self.ref_bands.len() as f32
        };
        let max_boost = 10.0 * self.strength;
        let max_cut = 6.0 * self.strength;
        let mut want: Vec<f32> = (0..nbd)
            .map(|i| {
                let d = (self.target[i] - (ldb[i] - off)) * self.strength;
                let d = d.clamp(-max_cut, max_boost);
                if i == 0 {
                    d.min(0.0) // never boost the lowest band
                } else {
                    d
                }
            })
            .collect();
        // smooth across bands
        let w2 = want.clone();
        for i in 0..nbd {
            let a = w2[i.saturating_sub(1)];
            let c = w2[(i + 1).min(nbd - 1)];
            want[i] = 0.25 * a + 0.5 * w2[i] + 0.25 * c;
        }
        for i in 0..nbd {
            self.eq_db[i] += smooth * (want[i] - self.eq_db[i]);
        }
        for (k, &(a, b, w)) in self.bin_map.iter().enumerate() {
            let db = self.eq_db[a] * (1.0 - w) + self.eq_db[b] * w;
            self.eq_lin[k] = 10f32.powf(db / 20.0);
        }
    }

    /// EQ + reverb suppression + AGC on one frame. `y` is the denoised half
    /// spectrum (modified in place), `clean_pow` its power before the voice
    /// gate, `nr_gain` the noise reducer's per-bin gain, `speech` whether
    /// this frame holds speech, `gate_open` whether the gate is open.
    pub fn process(&mut self, y: &mut [Complex32], clean_pow: &[f32], nr_gain: &[f32], speech: bool, gate_open: bool) {
        let nb = self.nb;
        let s = self.strength;

        // ---- long-term speech spectrum + EQ (speech frames only) ----
        if speech {
            let bp = self.band_powers(clean_pow);
            if !self.ltas_init {
                self.ltas = bp;
                self.ltas_init = true;
            } else {
                let a = (-self.hop_s / 3.0).exp();
                for (l, p) in self.ltas.iter_mut().zip(bp) {
                    *l = a * *l + (1.0 - a) * p;
                }
            }
            let sm = 1.0 - (-self.hop_s / 1.0).exp();
            self.update_eq(sm);
        }
        let mt = if gate_open { 1.0 } else { 0.0 };
        let coef = if mt > self.mix { 0.5 } else { 0.1 };
        self.mix += coef * (mt - self.mix);

        // ---- late reverb (Lebart), T60 from offset decays ----
        let a_s = 0.5;
        for k in 0..nb {
            self.psm[k] = a_s * self.psm[k] + (1.0 - a_s) * clean_pow[k];
        }
        let e_band: f32 = clean_pow[self.k300..self.k4k.max(self.k300 + 1)].iter().sum();
        let e_db = 10.0 * (e_band + EPS).log10();
        if speech {
            self.in_decay = false;
        } else if self.was_speech {
            // speech just ended: capture the next ~100 ms of decay
            self.in_decay = true;
            self.decay.clear();
        }
        if !speech {
            if self.in_decay {
                self.decay.push(e_db);
                if self.decay.len() == 12 {
                    self.estimate_t60();
                    self.in_decay = false;
                }
            } else {
                self.decay_floor = if self.decay_floor == 0.0 { e_db } else { 0.95 * self.decay_floor + 0.05 * e_db };
            }
        }
        self.was_speech = speech;
        let mut rev_gain = vec![1.0f32; nb];
        if s > 0.0 && self.hist.len() == self.nd {
            let old = &self.hist[0];
            let delta = 3.0 * std::f32::consts::LN_10 / self.t60;
            let td = self.nd as f32 * self.hop_s;
            let fac = (-2.0 * delta * td).exp();
            let floor = 10f32.powf(-8.0 * s / 20.0);
            for k in 0..nb {
                let lr = fac * old[k];
                let g = (1.0 - lr / (clean_pow[k] + EPS)).max(floor * floor).sqrt();
                rev_gain[k] = g;
            }
        }
        self.hist.push_back(self.psm.clone());
        if self.hist.len() > self.nd {
            self.hist.pop_front();
        }

        // ---- apply EQ (boost limited by NR confidence) and dereverb ----
        let mut out_pow = vec![0.0f32; nb];
        for k in 0..nb {
            let e = self.eq_lin[k];
            let e_eff = if e > 1.0 { 1.0 + (e - 1.0) * self.mix * nr_gain[k] } else { 1.0 + (e - 1.0) * self.mix };
            let g = e_eff * rev_gain[k];
            y[k] *= g;
            out_pow[k] = y[k].norm_sqr();
        }

        // ---- AGC (speech-only update) + compressor ----
        let lvl = self.level_db(&out_pow);
        if speech {
            if !self.speech_init {
                self.speech_db = lvl;
                self.speech_init = true;
            } else {
                let a = (-self.hop_s / 2.0).exp();
                let p = a * 10f32.powf(self.speech_db / 10.0) + (1.0 - a) * 10f32.powf(lvl / 10.0);
                self.speech_db = 10.0 * (p + EPS).log10();
            }
            let want = (AGC_TARGET_DB - self.speech_db).clamp(-AGC_RANGE_DB, AGC_RANGE_DB);
            let a = 1.0 - (-self.hop_s / 1.0).exp();
            self.agc_db += a * (want - self.agc_db);
        }
        let l2 = lvl + self.agc_db;
        let over = (l2 - COMP_THRESH_DB).max(0.0) * (1.0 - 1.0 / COMP_RATIO);
        let c = if over > self.comp_db { 1.0 - (-self.hop_s / 0.01).exp() } else { 1.0 - (-self.hop_s / 0.15).exp() };
        self.comp_db += c * (over - self.comp_db);
        let g = 10f32.powf((self.agc_db - self.comp_db) / 20.0);
        for v in y.iter_mut().take(nb) {
            *v *= g;
        }
    }

    fn estimate_t60(&mut self) {
        // least-squares slope (dB/frame) over the decay, ignoring the first frame
        let pts: Vec<(f32, f32)> =
            self.decay.iter().enumerate().skip(1).filter(|(_, &e)| e > self.decay_floor + 3.0).map(|(i, &e)| (i as f32, e)).collect();
        if pts.len() < 4 {
            return;
        }
        let n = pts.len() as f32;
        let mx = pts.iter().map(|p| p.0).sum::<f32>() / n;
        let my = pts.iter().map(|p| p.1).sum::<f32>() / n;
        let sxx: f32 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
        let sxy: f32 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
        let slope = sxy / sxx.max(EPS); // dB per frame
        if slope < -0.05 {
            let t60 = -60.0 / (slope / self.hop_s);
            if (0.08..=3.0).contains(&t60) {
                self.t60 = (0.8 * self.t60 + 0.2 * t60).clamp(0.15, 1.2);
            }
        }
    }

    /// Estimated reverberation time (s).
    pub fn t60(&self) -> f32 {
        self.t60
    }

    /// Peak limiter on one output sample.
    #[inline]
    pub fn limit(&mut self, x: f32) -> f32 {
        let a = x.abs();
        self.lim_env = if a > self.lim_env { a } else { self.lim_env * self.lim_rel + a * (1.0 - self.lim_rel) };
        if self.lim_env > LIMIT {
            x * LIMIT / self.lim_env
        } else {
            x
        }
    }
}

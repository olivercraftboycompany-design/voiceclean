//! The STFT engine shared by offline [`crate::clean`] and the streaming [`Cleaner`].
//!
//! Per hop (~8 ms):
//! 1. Analysis: Hann window (~32 ms), FFT, power spectrum, pitch (YIN),
//!    spectral flatness, onset features, raw voice activity.
//! 2. The frame waits in a short look-ahead queue. When enough future frames
//!    are known, the transient detector decides whether an onset is a
//!    non-speech impact (clang, pop, click, thud) or a speech plosive.
//! 3. Synthesis of the oldest frame: transient clamp → MCRA noise update →
//!    decision-directed a-priori SNR → MMSE-LSA (or Wiener) gain → harmonic
//!    comb boost / voice lock → voice gate → inverse FFT → weighted overlap-add.

use crate::enhance::Enhancer;
use crate::filters::Prefilter;
use crate::gain::{lsa_gain, wiener_gain};
use crate::noise::Mcra;
use crate::options::{Estimator, Options, Params};
use crate::pitch::{Pitch, PitchTracker};
use crate::profile::{band_shape, VoiceProfile};
use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use std::collections::VecDeque;
use std::sync::Arc;

const EPS: f32 = 1e-20;

/// Frame length (multiple of 32 samples, ~32 ms) for a sample rate.
pub(crate) fn frame_len(sr: u32) -> usize {
    (((0.032 * sr as f32) / 32.0).round() as usize * 32).max(128)
}

pub(crate) fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()) as f32).collect()
}

struct Frame {
    spec: Vec<Complex32>,
    pow: Vec<f32>,
    bg_ref: Vec<f32>,
    pitch: Pitch,
    energy: f32,
    prev_energy: f32,
    flat: f32,
    candidate: bool,
    voice_like: bool,
    prev_voiced: bool,
    vad_raw: bool,
    event_ref: Option<Vec<f32>>,
    event_fade: f32,
}

#[derive(Clone, Copy)]
struct Bands {
    k60: usize,
    k150: usize,
    k400: usize,
    k2k: usize,
    k3k: usize,
    k4k: usize,
    k8k: usize,
}

/// Real-time voice cleaner. Feed it audio in chunks of any size; it returns
/// the same number of samples, delayed by [`Cleaner::latency_samples`].
///
/// ```
/// use voiceclean::{Cleaner, Options};
/// let mut c = Cleaner::new(48_000, Options::default());
/// let chunk = vec![0.0f32; 480];          // 10 ms of mono audio
/// let out = c.process(&chunk);            // same length back
/// assert_eq!(out.len(), 480);
/// ```
pub struct Cleaner {
    sr: f32,
    n: usize,
    hop: usize,
    nb: usize,
    bin_hz: f32,
    opts: Options,
    prm: Params,
    pre: Option<Prefilter>,
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    buf: Vec<Complex32>,
    scratch: Vec<Complex32>,
    win: Vec<f32>,
    inbuf: Vec<f32>,
    fill: usize,
    ola: Vec<f32>,
    out: VecDeque<f32>,
    dry: VecDeque<f32>,
    latency: usize,
    queue: VecDeque<Frame>,
    k_look: usize,
    p_plos: usize,
    preroll: usize,
    gate_look: usize,
    mcra: Mcra,
    prev_a2: Vec<f32>,
    prev_g: Vec<f32>,
    dd_init: bool,
    bg: Vec<f32>,
    bg_init: bool,
    abs_floor: f32,
    pitch: PitchTracker,
    speech_level: f32,
    enh: Enhancer,
    voiced_hist: [bool; 2],
    last_energy: f32,
    ev_active: bool,
    ev_ref: Vec<f32>,
    ev_ref_energy: f32,
    ev_len: usize,
    ev_max: usize,
    gate: f32,
    hold: usize,
    hold_frames: usize,
    gate_rel: f32,
    bypass: bool,
    b: Bands,
    g: Vec<f32>,
    tg: Vec<f32>,
    powc: Vec<f32>,
}

impl Cleaner {
    /// Streaming cleaner with a causal front end (high-pass, hum notch).
    /// Latency is ~32 ms window + `opts.lookahead_ms`.
    ///
    /// Sample rates from 8 kHz to 192 kHz are supported; other rates panic.
    pub fn new(sample_rate: u32, opts: Options) -> Cleaner {
        crate::check_rate(sample_rate).expect("voiceclean: unsupported sample rate");
        let look = opts.lookahead_ms;
        let pre = (opts.highpass || opts.hum_removal).then(|| Prefilter::new(sample_rate, opts.highpass, opts.hum_removal));
        Cleaner::build(sample_rate, opts, pre, look)
    }

    /// Engine without a front end (the caller already filtered), with the given look-ahead.
    pub(crate) fn new_core(sample_rate: u32, opts: Options, lookahead_ms: f32) -> Cleaner {
        Cleaner::build(sample_rate, opts, None, lookahead_ms)
    }

    fn build(sample_rate: u32, opts: Options, pre: Option<Prefilter>, lookahead_ms: f32) -> Cleaner {
        let sr = sample_rate as f32;
        let n = frame_len(sample_rate);
        let hop = n / 4;
        let nb = n / 2 + 1;
        let bin_hz = sr / n as f32;
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(n);
        let ifft = planner.plan_fft_inverse(n);
        let scratch_len = fft.get_inplace_scratch_len().max(ifft.get_inplace_scratch_len());
        let win = hann(n);
        let hop_s = hop as f32 / sr;
        let k_look = ((lookahead_ms.max(0.0) / 1000.0) / hop_s).round() as usize;
        let k_look = k_look.min(32);
        let preroll = k_look.min(2);
        let p_plos = k_look - preroll;
        let latency = n - 1 + k_look * hop;
        let kof = |f: f32| ((f / bin_hz).round() as usize).min(nb - 1);
        let b = Bands {
            k60: kof(60.0),
            k150: kof(150.0),
            k400: kof(400.0),
            k2k: kof(2000.0),
            k3k: kof(3000.0),
            k4k: kof(4000.0),
            k8k: kof(8000.0),
        };
        let prm = Params::new(opts.strength);
        let ev_max = (prm.event_max_ms / 1000.0 / hop_s).round() as usize;
        let pitch = PitchTracker::new(sr, n, &win);
        let enh = Enhancer::new(sr, n, hop, opts.demuffle_strength);
        let abs_floor = (1e-4 * n as f32 * 0.25).powi(2);
        let mut out = VecDeque::with_capacity(latency + 4 * hop);
        out.extend(std::iter::repeat(0.0).take((k_look + 1) * hop - 1));
        let mut dry = VecDeque::with_capacity(latency + 1);
        dry.extend(std::iter::repeat(0.0).take(latency));
        Cleaner {
            sr,
            n,
            hop,
            nb,
            bin_hz,
            opts,
            prm,
            pre,
            fft,
            ifft,
            buf: vec![Complex32::new(0.0, 0.0); n],
            scratch: vec![Complex32::new(0.0, 0.0); scratch_len],
            win,
            inbuf: vec![0.0; n],
            fill: 0,
            ola: vec![0.0; n],
            out,
            dry,
            latency,
            queue: VecDeque::with_capacity(k_look + 2),
            k_look,
            p_plos,
            preroll,
            gate_look: k_look.min(3),
            mcra: Mcra::new(nb, (1.0 / hop_s).round() as usize),
            prev_a2: vec![0.0; nb],
            prev_g: vec![1.0; nb],
            dd_init: false,
            bg: vec![0.0; nb],
            bg_init: false,
            abs_floor,
            pitch,
            speech_level: 0.0,
            enh,
            voiced_hist: [false; 2],
            last_energy: 0.0,
            ev_active: false,
            ev_ref: vec![0.0; nb],
            ev_ref_energy: 0.0,
            ev_len: 0,
            ev_max,
            gate: 1.0,
            hold: 0,
            hold_frames: (0.2 / hop_s).round() as usize,
            gate_rel: (-hop_s / 0.08).exp(),
            bypass: false,
            b,
            g: vec![1.0; nb],
            tg: vec![1.0; nb],
            powc: vec![0.0; nb],
        }
    }

    /// Delay between input and output, in samples.
    pub fn latency_samples(&self) -> usize {
        self.latency
    }
    /// Analysis frame length in samples (~32 ms).
    pub fn frame_size(&self) -> usize {
        self.n
    }
    /// Hop size in samples (frame/4).
    pub fn hop_size(&self) -> usize {
        self.hop
    }
    pub fn sample_rate(&self) -> u32 {
        self.sr as u32
    }
    /// A/B: when true the output is the untouched input, delayed by the same latency.
    pub fn set_bypass(&mut self, on: bool) {
        self.bypass = on;
    }
    pub fn bypass(&self) -> bool {
        self.bypass
    }
    pub fn set_strength(&mut self, s: crate::Strength) {
        self.opts.strength = s;
        self.prm = Params::new(s);
        self.ev_max = (self.prm.event_max_ms / 1000.0 / (self.hop as f32 / self.sr)).round() as usize;
    }
    pub fn set_transients(&mut self, on: bool) {
        self.opts.transients = on;
    }
    pub fn set_voice_profile(&mut self, p: Option<VoiceProfile>) {
        self.opts.voice_profile = p;
    }
    /// Turn the enhancement stage (EQ, dereverb, AGC, limiter) on/off.
    pub fn set_enhance(&mut self, on: bool) {
        self.opts.enhance = on;
    }
    /// De-muffle / dereverb strength, 0.0–1.0.
    pub fn set_demuffle_strength(&mut self, s: f32) {
        self.opts.demuffle_strength = s.clamp(0.0, 1.0);
        self.enh.set_strength(s);
    }
    /// Current reverberation-time estimate used by the dereverb (seconds).
    pub fn reverb_time(&self) -> f32 {
        self.enh.t60()
    }
    pub fn options(&self) -> &Options {
        &self.opts
    }
    /// Hum frequencies currently notched by the streaming front end.
    pub fn hum_frequencies(&self) -> Vec<f32> {
        self.pre.as_ref().map(|p| p.hum_frequencies().to_vec()).unwrap_or_default()
    }

    pub(crate) fn prime_noise(&mut self, noise: &[f32]) {
        self.mcra.prime(noise);
    }

    pub(crate) fn prime_enhancer(&mut self, speech_pow: &[f32]) {
        self.enh.prime(speech_pow);
    }

    /// Process a chunk. Returns exactly `input.len()` samples.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let mut out = vec![0.0; input.len()];
        self.process_into(input, &mut out);
        out
    }

    /// Process a chunk into a caller-provided buffer (no allocation after warm-up).
    /// Panics if the lengths differ.
    pub fn process_into(&mut self, input: &[f32], output: &mut [f32]) {
        assert_eq!(input.len(), output.len(), "input and output must have the same length");
        for (i, &raw) in input.iter().enumerate() {
            let raw = if raw.is_finite() { raw } else { 0.0 };
            self.dry.push_back(raw);
            let dry = self.dry.pop_front().unwrap_or(0.0);
            let x = match &mut self.pre {
                Some(p) => p.process(raw),
                None => raw,
            };
            self.inbuf[self.n - self.hop + self.fill] = x;
            self.fill += 1;
            if self.fill == self.hop {
                self.run_frame();
                self.inbuf.copy_within(self.hop.., 0);
                self.fill = 0;
            }
            let y = self.out.pop_front().unwrap_or(0.0);
            output[i] = if self.bypass {
                dry
            } else if self.opts.enhance {
                safety_clip(self.enh.limit(y))
            } else {
                safety_clip(y)
            };
        }
    }

    /// Push `latency_samples()` of silence through and return the tail.
    pub fn flush(&mut self) -> Vec<f32> {
        let z = vec![0.0; self.latency];
        self.process(&z)
    }

    fn run_frame(&mut self) {
        for j in 0..self.n {
            self.buf[j] = Complex32::new(self.inbuf[j] * self.win[j], 0.0);
        }
        self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
        let spec: Vec<Complex32> = self.buf[..self.nb].to_vec();
        let pow: Vec<f32> = spec.iter().map(|c| c.norm_sqr()).collect();
        let frame = self.analyze(spec, pow);
        self.queue.push_back(frame);
        self.evaluate();
        if self.queue.len() > self.k_look {
            let f = self.queue.pop_front().unwrap();
            self.synthesize(f);
        }
    }

    fn analyze(&mut self, spec: Vec<Complex32>, pow: Vec<f32>) -> Frame {
        let b = self.b;
        if !self.bg_init {
            for k in 0..self.nb {
                self.bg[k] = pow[k].max(self.abs_floor);
            }
            self.bg_init = true;
        }
        let noise = if self.mcra.init { Some(&self.mcra.lambda[..]) } else { None };
        let pitch = self.pitch.estimate(&pow, noise);

        let hi = b.k8k.max(b.k150 + 1);
        let (mut e, mut ebg, mut jumps, mut lsum, mut lnsum) = (0.0f32, 0.0f32, 0usize, 0.0f32, 0.0f32);
        for k in b.k150..hi {
            e += pow[k];
            ebg += self.bg[k];
            if pow[k] > 10.0 * self.bg[k] {
                jumps += 1;
            }
            lsum += pow[k];
            lnsum += (pow[k] + EPS).ln();
        }
        let cnt = (hi - b.k150) as f32;
        let jump_frac = jumps as f32 / cnt;
        let rise_db = 10.0 * ((e + EPS) / (ebg + EPS)).log10();
        let flat = ((lnsum / cnt).exp() / (lsum / cnt + EPS)).clamp(0.0, 1.0);
        let (mut el, mut elb) = (0.0f32, 0.0f32);
        for k in b.k60..b.k400.max(b.k60 + 1) {
            el += pow[k];
            elb += self.bg[k];
        }
        let low_rise_db = 10.0 * ((el + EPS) / (elb + EPS)).log10();
        let prev_voiced = self.voiced_hist[0] || self.voiced_hist[1];

        let onset = (jump_frac > 0.3 && rise_db > 8.0)
            || (jump_frac > 0.5 && rise_db > 3.0)
            || (low_rise_db > 12.0 && rise_db > 4.0);
        let loud = self.speech_level > 0.0 && e > 3.0 * self.speech_level;
        let nonspeech = (!pitch.voiced && (pitch.harmonicity < 0.35 || flat > 0.3))
            || flat > 0.35
            || (loud && pitch.harmonicity < 0.6);
        let candidate = self.opts.transients && onset && nonspeech;

        // raw voice activity, using the (slightly lagging) noise estimate
        let vad_raw = if self.mcra.init {
            let lam = &self.mcra.lambda;
            let (mut s, mut nz, mut sh, mut nh) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for k in b.k150..b.k4k.max(b.k150 + 1) {
                s += pow[k];
                nz += lam[k];
            }
            for k in b.k2k..b.k8k.max(b.k2k + 1) {
                sh += pow[k];
                nh += lam[k];
            }
            let snr = 10.0 * ((s + EPS) / (nz + EPS)).log10();
            let snr_hf = 10.0 * ((sh + EPS) / (nh + EPS)).log10();
            !candidate && ((pitch.voiced && snr > 2.0) || snr > 9.0 || snr_hf > 10.0)
        } else {
            pitch.voiced
        };

        // Any speaker counts: voiced, plausible voice pitch, and real energy at
        // the 1st/2nd harmonic (rejects the pseudo-pitch of ringing metal).
        let voice_like = pitch.voiced && pitch.harmonicity > 0.5 && pitch.f0 <= 420.0 && (pitch.f0 <= 300.0 || {
            let tot: f32 = pow[b.k60..b.k4k.max(b.k60 + 1)].iter().sum();
            let mut low = 0.0f32;
            for m in 1..=2 {
                let kc = (m as f32 * pitch.f0 / self.bin_hz).round() as usize;
                for k in kc.saturating_sub(1)..=(kc + 1).min(self.nb - 1) {
                    low += pow[k];
                }
            }
            low > 0.05 * tot
        });
        let talkerish = match &self.opts.voice_profile {
            Some(p) => pitch.voiced && p.contains_f0(pitch.f0),
            None => voice_like,
        };
        if talkerish && vad_raw && !candidate && !self.ev_active {
            if self.speech_level <= 0.0 {
                self.speech_level = e;
            } else if e > self.speech_level {
                self.speech_level = 0.9 * self.speech_level + 0.1 * e;
            } else {
                self.speech_level = 0.995 * self.speech_level + 0.005 * e;
            }
        }
        self.voiced_hist = [pitch.voiced, self.voiced_hist[0]];

        let bg_ref = self.bg.clone();
        // always track; a sustained sound stops looking like an onset within ~3 frames
        for k in 0..self.nb {
            let p = pow[k].min(4.0 * self.bg[k]);
            self.bg[k] = (0.6 * self.bg[k] + 0.4 * p).max(self.abs_floor);
        }
        Frame {
            spec,
            pow,
            bg_ref,
            pitch,
            energy: e,
            prev_energy: std::mem::replace(&mut self.last_energy, e),
            flat,
            candidate,
            voice_like,
            prev_voiced,
            vad_raw,
            event_ref: None,
            event_fade: 1.0,
        }
    }

    /// Is this frame a voice we want to keep? Without a profile: *any*
    /// speaker's voicing. With a voice-lock profile: only pitches in its range.
    fn talker_like(&self, f: &Frame) -> bool {
        match &self.opts.voice_profile {
            Some(prof) => f.pitch.voiced && prof.contains_f0(f.pitch.f0),
            None => f.voice_like,
        }
    }

    fn band_energy(&self, p: &[f32]) -> f32 {
        p[self.b.k150..self.b.k8k.max(self.b.k150 + 1)].iter().sum()
    }

    fn is_plosive(&self, e: usize) -> bool {
        let f = &self.queue[e];
        // a plosive burst follows a closure (near-silence) ...
        if f.prev_voiced && f.prev_energy > 0.3 * f.energy {
            return false; // mid-vowel: no closure before it
        }
        if f.prev_voiced && f.flat > 0.3 {
            return false; // noise-like burst in the middle of voicing
        }
        // ... and is not louder than the talker's vowels
        let peak = (0..=2.min(self.queue.len() - 1 - e)).map(|j| self.queue[e + j].energy).fold(0.0f32, f32::max);
        if self.speech_level > 0.0 && peak > 2.0 * self.speech_level {
            return false;
        }
        if self.p_plos == 0 {
            return self.speech_level > 0.0 && f.energy <= self.speech_level;
        }
        // ... and is followed by the talker's own voicing
        let first_voiced = (1..=self.p_plos).map(|j| &self.queue[e + j]).find(|q| q.pitch.voiced);
        match first_voiced {
            Some(q) if self.talker_like(q) => {}
            _ => return false,
        }
        let need = (self.p_plos / 3).clamp(1, 2);
        let voiced = (1..=self.p_plos).filter(|j| self.talker_like(&self.queue[e + j])).count();
        voiced >= need
    }

    fn evaluate(&mut self) {
        let len = self.queue.len();
        if len < self.p_plos + 1 {
            return;
        }
        let e = len - 1 - self.p_plos;
        if self.ev_active {
            self.ev_len += 1;
            let f = &self.queue[e];
            let new_hit = f.candidate && f.energy > 2.0 * self.ev_ref_energy;
            if new_hit {
                self.ev_len = 0;
            }
            // the talker's own voicing at normal loudness ends the event
            let speech_took_over = self.talker_like(f)
                && f.pitch.harmonicity > 0.6
                && self.speech_level > 0.0
                && f.energy < 2.0 * self.speech_level;
            if (!new_hit && f.energy < 2.0 * self.ev_ref_energy) || self.ev_len > self.ev_max || speech_took_over {
                self.ev_active = false;
            } else {
                let remain = self.ev_max.saturating_sub(self.ev_len);
                let fade = if remain < 4 { remain as f32 / 4.0 } else { 1.0 };
                let r = self.ev_ref.clone();
                let f = &mut self.queue[e];
                f.event_ref = Some(r);
                f.event_fade = fade;
            }
        }
        if !self.ev_active && self.queue[e].candidate && !self.is_plosive(e) {
            self.ev_active = true;
            self.ev_ref = self.queue[e].bg_ref.clone();
            self.ev_ref_energy = self.band_energy(&self.ev_ref).max(EPS);
            self.ev_len = 0;
            for j in 0..=self.preroll.min(e) {
                let f = &mut self.queue[e - j];
                if f.event_ref.is_none() {
                    f.event_ref = Some(self.ev_ref.clone());
                    f.event_fade = 1.0;
                }
            }
        }
    }

    /// Comb weight of bin k for fundamental f0: 1 on a harmonic, 0 between.
    #[inline]
    fn comb(&self, k: usize, f0: f32) -> f32 {
        let fk = k as f32 * self.bin_hz;
        let m = (fk / f0).round();
        if m < 1.0 {
            return 0.0;
        }
        let d = (fk - m * f0).abs();
        let d0 = 0.6 * self.bin_hz;
        (1.0 - (d - d0) / (0.8 * self.bin_hz)).clamp(0.0, 1.0)
    }

    fn synthesize(&mut self, f: Frame) {
        let nb = self.nb;
        let b = self.b;
        let prm = self.prm.clone();
        let pitch = f.pitch;
        let resolved = pitch.voiced && pitch.f0 > 2.2 * self.bin_hz;

        // --- voice lock decision (needs a profile) ---
        let mut other = false;
        let mut is_target = true;
        if let Some(prof) = &self.opts.voice_profile {
            if pitch.voiced && pitch.harmonicity > 0.4 {
                let mut out = !prof.contains_f0(pitch.f0);
                if !out {
                    let shape = band_shape(&f.pow, self.bin_hz);
                    out = prof.envelope_distance(&shape) > prof.envelope_threshold + 4.0;
                }
                other = out;
                is_target = !out;
            }
        }

        // --- 1. transient clamp ---
        for k in 0..nb {
            self.tg[k] = 1.0;
        }
        if self.opts.transients {
            if let Some(r) = &f.event_ref {
                let protect = resolved && pitch.harmonicity > 0.5 && is_target && self.talker_like(&f);
                for k in 0..nb {
                    let lim = 2.0 * r[k];
                    if f.pow[k] > lim {
                        let mut gk = (lim / f.pow[k]).sqrt().max(prm.transient_floor);
                        if f.event_fade < 1.0 {
                            gk = gk.powf(f.event_fade);
                        }
                        if protect && k < b.k4k {
                            gk = gk.max(self.comb(k, pitch.f0));
                        }
                        self.tg[k] = gk;
                    }
                }
            }
        }
        for k in 0..nb {
            self.powc[k] = f.pow[k] * self.tg[k] * self.tg[k];
        }

        // --- 2./3. noise estimate + MMSE-LSA gain ---
        if self.opts.noise_reduction {
            if f.event_ref.is_none() || !self.mcra.init {
                self.mcra.update(&self.powc);
            }
            let speechy = f.vad_raw;
            for k in 0..nb {
                let lam = self.mcra.lambda[k] * prm.over_sub;
                let gamma = (self.powc[k] / lam).min(1e4);
                let ml = (gamma - 1.0).max(0.0);
                let xi = if self.dd_init {
                    prm.alpha_dd * (self.prev_a2[k] / lam).min(1e4) + (1.0 - prm.alpha_dd) * ml
                } else {
                    ml
                }
                .max(prm.xi_min);
                let mut gk = match self.opts.estimator {
                    Estimator::LogMmse => lsa_gain(xi, gamma),
                    Estimator::Wiener => wiener_gain(xi),
                };
                if !speechy {
                    // noise-only frame: smooth over time to avoid musical tones
                    gk = 0.5 * gk + 0.5 * self.prev_g[k].min(gk * 3.0);
                }
                self.g[k] = gk.clamp(prm.gmin, 1.0);
            }
            if !speechy {
                // median-of-3 across frequency removes isolated "twinkles"
                let mut prev = self.g[0];
                for k in 1..nb - 1 {
                    let (a, c, d) = (prev, self.g[k], self.g[k + 1]);
                    prev = c;
                    self.g[k] = a.max(c).min(a.min(c).max(d));
                }
            }
            for k in 0..nb {
                self.prev_g[k] = self.g[k];
                self.prev_a2[k] = self.g[k] * self.g[k] * self.powc[k];
            }
            self.dd_init = true;
        } else {
            for k in 0..nb {
                self.g[k] = 1.0;
            }
        }

        // --- 4. harmonic comb boost / voice lock ---
        if resolved {
            if other {
                for k in 0..b.k4k {
                    let w = self.comb(k, pitch.f0);
                    self.g[k] *= 1.0 - (1.0 - prm.lock_floor) * w;
                }
            } else if self.opts.harmonic_boost {
                let ih = prm.interharmonic + if self.opts.voice_profile.is_some() { 0.25 } else { 0.0 };
                let h = pitch.harmonicity;
                for k in 0..b.k3k.max(b.k4k) {
                    let w = self.comb(k, pitch.f0);
                    let gk = self.g[k];
                    let boosted = gk + prm.boost * h * w * (1.0 - gk);
                    // trim between harmonics only where the bin is noisy (gk < 1)
                    self.g[k] = if k < b.k3k { boosted * (1.0 - ih.min(0.9) * h * (1.0 - w) * (1.0 - gk)) } else { boosted };
                }
            }
        }

        // --- 5. voice gate ---
        let transient_only_f = f.event_ref.is_some() && !self.talker_like(&f);
        let speech_frame = f.vad_raw && !transient_only_f && !other;
        let mut gate_open = speech_frame;
        let gate = if self.opts.voice_gate {
            let transient_only = f.event_ref.is_some() && !self.talker_like(&f);
            let speech_now = f.vad_raw && !transient_only && !other;
            let ahead = self.queue.iter().take(self.gate_look).any(|q| q.vad_raw && q.event_ref.is_none());
            let target = if speech_now || ahead {
                self.hold = self.hold_frames;
                gate_open = true;
                1.0
            } else if self.hold > 0 {
                self.hold -= 1;
                gate_open = true;
                1.0
            } else {
                prm.gate_floor
            };
            self.gate = if target >= self.gate { target } else { self.gate * self.gate_rel + target * (1.0 - self.gate_rel) };
            self.gate
        } else {
            1.0
        };
        let frame_gain = gate * if other { prm.lock_frame } else { 1.0 };

        // --- apply, inverse FFT, overlap-add ---
        for k in 0..nb {
            let gk = self.tg[k] * self.g[k] * frame_gain;
            self.buf[k] = f.spec[k] * gk;
        }
        // --- 6. voice enhancement (de-muffle EQ, dereverb, AGC) ---
        if self.opts.enhance {
            for k in 0..nb {
                let g = self.tg[k] * self.g[k];
                self.powc[k] = f.pow[k] * g * g;
            }
            let nr = if self.opts.noise_reduction { &self.g[..] } else { &self.tg[..] };
            self.enh.process(&mut self.buf[..nb], &self.powc, nr, speech_frame, gate_open);
        }
        for k in 1..self.n - nb + 1 {
            self.buf[self.n - k] = self.buf[k].conj();
        }
        self.ifft.process_with_scratch(&mut self.buf, &mut self.scratch);
        let norm = 1.0 / (self.n as f32 * 1.5);
        for j in 0..self.n {
            self.ola[j] += self.buf[j].re * self.win[j] * norm;
        }
        self.out.extend(self.ola[..self.hop].iter().copied());
        self.ola.copy_within(self.hop.., 0);
        let n = self.n;
        for v in self.ola[n - self.hop..].iter_mut() {
            *v = 0.0;
        }
    }
}

#[inline]
fn safety_clip(y: f32) -> f32 {
    let a = y.abs();
    if a <= 0.98 {
        y
    } else {
        y.signum() * (0.98 + 0.02 * ((a - 0.98) / 0.02).tanh())
    }
}

/// Mean power spectrum of the quietest 15% of frames: a non-causal noise
/// estimate used to start the offline noise tracker in the right place.
pub(crate) fn quiet_frames_noise(x: &[f32], sr: u32) -> Option<Vec<f32>> {
    offline_estimates(x, sr).map(|(n, _)| n)
}

/// (noise PSD from the quietest 15% of frames, mean speech PSD of frames
/// clearly above it with the noise subtracted).
pub(crate) fn offline_estimates(x: &[f32], sr: u32) -> Option<(Vec<f32>, Option<Vec<f32>>)> {
    let n = frame_len(sr);
    let hop = n / 4;
    if x.len() < n * 2 {
        return None;
    }
    let nb = n / 2 + 1;
    let win = hann(n);
    let fft = FftPlanner::new().plan_fft_forward(n);
    let mut buf = vec![Complex32::new(0.0, 0.0); n];
    let mut frames: Vec<(f32, Vec<f32>)> = Vec::new();
    let mut start = 0;
    while start + n <= x.len() {
        for j in 0..n {
            buf[j] = Complex32::new(x[start + j] * win[j], 0.0);
        }
        fft.process(&mut buf);
        let p: Vec<f32> = buf[..nb].iter().map(|c| c.norm_sqr()).collect();
        let e: f32 = p.iter().sum();
        frames.push((e, p));
        start += hop;
    }
    frames.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let take = ((frames.len() as f32 * 0.15).ceil() as usize).max(1);
    let frames: Vec<(f32, Vec<f32>)> = frames;
    let mut acc = vec![0.0f32; nb];
    for (_, p) in frames.iter().take(take) {
        for k in 0..nb {
            acc[k] += p[k];
        }
    }
    for v in acc.iter_mut() {
        *v = (*v / take as f32).max(EPS);
    }
    let ne: f32 = acc.iter().sum();
    let mut sp = vec![0.0f32; nb];
    let mut cnt = 0usize;
    for (e, p) in frames.iter() {
        if *e > 6.0 * ne {
            for k in 0..nb {
                sp[k] += (p[k] - acc[k]).max(0.0);
            }
            cnt += 1;
        }
    }
    let speech = (cnt >= 10).then(|| sp.iter().map(|v| (v / cnt as f32).max(EPS)).collect());
    Some((acc, speech))
}

/// Offline analysis for profile learning: F0 and band shape of every clearly voiced frame.
pub(crate) fn analyze_voiced_frames(audio: &[f32], sr: u32) -> (Vec<f32>, Vec<[f32; crate::profile::N_BANDS]>) {
    let mut x: Vec<f32> = audio.iter().map(|&v| if v.is_finite() { v } else { 0.0 }).collect();
    crate::filters::zero_phase_prefilter(&mut x, sr, true, true);
    let n = frame_len(sr);
    let hop = n / 4;
    let nb = n / 2 + 1;
    let bin_hz = sr as f32 / n as f32;
    let win = hann(n);
    let noise = quiet_frames_noise(&x, sr);
    let mut tracker = PitchTracker::new(sr as f32, n, &win);
    let fft = FftPlanner::new().plan_fft_forward(n);
    let mut buf = vec![Complex32::new(0.0, 0.0); n];
    let mut pows = Vec::new();
    let mut start = 0;
    while start + n <= x.len() {
        for j in 0..n {
            buf[j] = Complex32::new(x[start + j] * win[j], 0.0);
        }
        fft.process(&mut buf);
        pows.push(buf[..nb].iter().map(|c| c.norm_sqr()).collect::<Vec<f32>>());
        start += hop;
    }
    let maxe = pows.iter().map(|p| p.iter().sum::<f32>()).fold(0.0f32, f32::max);
    let (mut f0s, mut shapes) = (Vec::new(), Vec::new());
    for p in &pows {
        let pitch = tracker.estimate(p, noise.as_deref());
        let e: f32 = p.iter().sum();
        if pitch.voiced && pitch.harmonicity > 0.5 && e > maxe * 1e-3 {
            f0s.push(pitch.f0);
            let clean: Vec<f32> = match &noise {
                Some(nz) => p.iter().zip(nz).map(|(a, b)| (a - b).max(a * 0.01)).collect(),
                None => p.clone(),
            };
            shapes.push(band_shape(&clean, bin_hz));
        }
    }
    (f0s, shapes)
}

/// Offline clean of one channel (see [`crate::clean`]).
pub(crate) fn clean_offline(audio: &[f32], sr: u32, opts: &Options) -> Vec<f32> {
    let mut x: Vec<f32> = audio.iter().map(|&v| if v.is_finite() { v } else { 0.0 }).collect();
    if opts.highpass || opts.hum_removal {
        crate::filters::zero_phase_prefilter(&mut x, sr, opts.highpass, opts.hum_removal);
    }
    let look = opts.lookahead_ms.max(96.0);
    let mut c = Cleaner::new_core(sr, opts.clone(), look);
    if let Some((nz, speech)) = offline_estimates(&x, sr) {
        if opts.noise_reduction {
            c.prime_noise(&nz);
        }
        if opts.enhance {
            if let Some(sp) = speech {
                c.prime_enhancer(&sp);
            }
        }
    }
    let lat = c.latency_samples();
    let mut y = c.process(&x);
    y.extend(c.flush());
    y.drain(..lat);
    y.truncate(audio.len());
    y
}

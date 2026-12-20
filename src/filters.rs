//! Time-domain front end: biquads, high/low-pass, mains-hum detection and notches.

use std::f64::consts::PI;

/// A second-order IIR section (RBJ cookbook), transposed direct form II, f64 state.
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn from_raw(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Biquad {
        Biquad { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: 0.0, z2: 0.0 }
    }
    fn wc(sr: f32, f: f32, q: f32) -> (f64, f64) {
        let w = 2.0 * PI * (f as f64) / (sr as f64);
        (w.cos(), w.sin() / (2.0 * q as f64))
    }
    /// High-pass at `f` Hz with quality `q` (0.7071 = Butterworth).
    pub fn highpass(sr: f32, f: f32, q: f32) -> Biquad {
        let (c, al) = Self::wc(sr, f, q);
        Self::from_raw((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + al, -2.0 * c, 1.0 - al)
    }
    /// Low-pass at `f` Hz with quality `q`.
    pub fn lowpass(sr: f32, f: f32, q: f32) -> Biquad {
        let (c, al) = Self::wc(sr, f, q);
        Self::from_raw((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + al, -2.0 * c, 1.0 - al)
    }
    /// Notch at `f` Hz; bandwidth is roughly `f / q`.
    pub fn notch(sr: f32, f: f32, q: f32) -> Biquad {
        let (c, al) = Self::wc(sr, f, q);
        Self::from_raw(1.0, -2.0 * c, 1.0, 1.0 + al, -2.0 * c, 1.0 - al)
    }
    /// Filter one sample.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let x = x as f64;
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y as f32
    }
    #[inline]
    fn process64(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
    /// Clear the filter state.
    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Zero-phase (forward-backward) filtering through a chain of biquads.
/// Reflect-pads the ends to avoid edge transients.
pub fn filtfilt(chain: &[Biquad], x: &mut [f32], pad: usize) {
    if x.is_empty() || chain.is_empty() {
        return;
    }
    let n = x.len();
    let pad = pad.min(n - 1);
    let mut v: Vec<f64> = Vec::with_capacity(n + 2 * pad);
    let (x0, xn) = (x[0] as f64, x[n - 1] as f64);
    for i in (1..=pad).rev() {
        v.push(2.0 * x0 - x[i] as f64);
    }
    v.extend(x.iter().map(|&s| s as f64));
    for i in 1..=pad {
        v.push(2.0 * xn - x[n - 1 - i] as f64);
    }
    for f in chain {
        let mut f = *f;
        f.reset();
        for s in v.iter_mut() {
            *s = f.process64(*s);
        }
        f.reset();
        for s in v.iter_mut().rev() {
            *s = f.process64(*s);
        }
    }
    for i in 0..n {
        x[i] = v[i + pad] as f32;
    }
}

fn lowpass_cutoff(sr: f32) -> f32 {
    (0.45 * sr).min(12_000.0)
}

/// Windowed Goertzel power at frequency `f`.
fn goertzel(x: &[f32], win: &[f32], f: f64, sr: f64) -> f64 {
    let w = 2.0 * PI * f / sr;
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for (s, w) in x.iter().zip(win) {
        let s0 = (*s as f64) * (*w as f64) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    s1 * s1 + s2 * s2 - coeff * s1 * s2
}

/// Result of analysing one block for mains hum.
#[derive(Clone, Debug, PartialEq)]
pub struct HumReport {
    /// 50.0 or 60.0
    pub base: f32,
    /// Hum frequencies to notch.
    pub freqs: Vec<f32>,
}

/// Detects 50/60 Hz mains hum (and its harmonics) from ~0.5 s blocks.
#[derive(Clone, Debug)]
pub struct HumDetector {
    sr: f32,
    block: usize,
    win: Vec<f32>,
    buf: Vec<f32>,
    on_count: u32,
    off_count: u32,
    last: Option<HumReport>,
    active: Option<HumReport>,
}

const SIDE_HZ: f64 = 7.0;

impl HumDetector {
    pub fn new(sr: f32) -> HumDetector {
        let block = (sr * 0.5) as usize;
        let win = (0..block)
            .map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / block as f64).cos()) as f32)
            .collect();
        HumDetector { sr, block, win, buf: Vec::with_capacity(block), on_count: 0, off_count: 0, last: None, active: None }
    }

    /// Analyse one block (length = 0.5 s). Returns Some if hum is clearly present.
    pub fn analyze_block(&self, x: &[f32]) -> Option<HumReport> {
        let sr = self.sr as f64;
        let energy: f64 = x.iter().map(|&s| (s as f64) * (s as f64)).sum();
        if energy < 1e-10 * x.len() as f64 {
            return None;
        }
        let maxf = (0.45 * sr).min(1000.0);
        let mut best: Option<(f64, HumReport)> = None;
        for &base in &[50.0f64, 60.0] {
            let mut score = 0.0;
            let mut strong = 0;
            let mut freqs = Vec::new();
            for h in 1..=12 {
                let f = base * h as f64;
                if f + SIDE_HZ > maxf {
                    break;
                }
                let peak = goertzel(x, &self.win, f, sr);
                let side = 0.5 * (goertzel(x, &self.win, f - SIDE_HZ, sr) + goertzel(x, &self.win, f + SIDE_HZ, sr));
                let ratio_db = 10.0 * ((peak + 1e-20) / (side + 1e-20)).log10();
                // The peak must also carry real energy, not just be a quiet line.
                let rel_db = 10.0 * ((peak + 1e-20) / (energy * x.len() as f64 * 0.375 + 1e-20)).log10();
                if h <= 4 {
                    score += ratio_db.clamp(-10.0, 30.0);
                    if ratio_db > 10.0 && rel_db > -60.0 {
                        strong += 1;
                    }
                }
                if ratio_db > 6.0 && rel_db > -70.0 {
                    freqs.push(f as f32);
                }
            }
            if strong >= 2 && !freqs.is_empty() {
                let rep = HumReport { base: base as f32, freqs };
                if best.as_ref().map_or(true, |(s, _)| score > *s) {
                    best = Some((score, rep));
                }
            }
        }
        best.map(|(_, r)| r)
    }

    /// Feed one sample (streaming). Returns Some(new state) when the active hum set changes.
    pub fn push(&mut self, x: f32) -> Option<Option<HumReport>> {
        self.buf.push(x);
        if self.buf.len() < self.block {
            return None;
        }
        let rep = self.analyze_block(&self.buf);
        self.buf.clear();
        let prev = self.active.clone();
        match rep {
            Some(r) => {
                self.off_count = 0;
                let same_as_last = self.last.as_ref().map_or(false, |l| l.base == r.base);
                self.on_count = if same_as_last { self.on_count + 1 } else { 1 };
                self.last = Some(r.clone());
                let changed_base = self.active.as_ref().map_or(true, |a| a.base != r.base);
                if self.on_count >= 2 && changed_base {
                    self.active = Some(r);
                } else if let Some(a) = &mut self.active {
                    if a.base == r.base {
                        // grow the notch set with newly seen harmonics
                        for f in r.freqs {
                            if !a.freqs.contains(&f) {
                                a.freqs.push(f);
                            }
                        }
                    }
                }
            }
            None => {
                self.on_count = 0;
                self.last = None;
                self.off_count += 1;
                if self.off_count >= 8 {
                    self.active = None;
                }
            }
        }
        if self.active != prev {
            Some(self.active.clone())
        } else {
            None
        }
    }

    /// Analyse a whole recording (offline). Hum is reported when it shows up
    /// in at least 25% of blocks.
    pub fn detect_offline(sr: f32, x: &[f32]) -> Option<HumReport> {
        let det = HumDetector::new(sr);
        let nblocks = x.len() / det.block;
        if nblocks == 0 {
            return None;
        }
        let mut counts = [0usize; 2];
        let mut fcount: Vec<(f32, usize)> = Vec::new();
        let mut reps = Vec::new();
        for b in 0..nblocks {
            if let Some(r) = det.analyze_block(&x[b * det.block..(b + 1) * det.block]) {
                counts[(r.base == 60.0) as usize] += 1;
                reps.push(r);
            }
        }
        let (idx, cnt) = if counts[1] >= counts[0] { (1, counts[1]) } else { (0, counts[0]) };
        if cnt == 0 || (cnt as f32) < 0.25 * nblocks as f32 {
            return None;
        }
        let base = if idx == 1 { 60.0 } else { 50.0 };
        for r in reps.iter().filter(|r| r.base == base) {
            for f in &r.freqs {
                match fcount.iter_mut().find(|(g, _)| g == f) {
                    Some(e) => e.1 += 1,
                    None => fcount.push((*f, 1)),
                }
            }
        }
        let mut freqs: Vec<f32> =
            fcount.into_iter().filter(|(_, c)| (*c as f32) >= 0.25 * cnt as f32).map(|(f, _)| f).collect();
        freqs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if freqs.is_empty() {
            return None;
        }
        Some(HumReport { base, freqs })
    }
}

fn notch_for(sr: f32, f: f32) -> Biquad {
    // ~3 Hz wide notch, never wider than 1/10 of the frequency
    Biquad::notch(sr, f, (f / 3.0).max(10.0))
}

/// Causal front end used by the streaming [`crate::Cleaner`]:
/// 4th-order Butterworth high-pass at 80 Hz, 2nd-order low-pass, adaptive hum notches.
#[derive(Clone, Debug)]
pub struct Prefilter {
    sr: f32,
    hp: Option<[Biquad; 2]>,
    lp: Option<Biquad>,
    notches: Vec<Biquad>,
    hum: Option<HumDetector>,
    hum_freqs: Vec<f32>,
}

impl Prefilter {
    pub fn new(sr: u32, highpass: bool, hum_removal: bool) -> Prefilter {
        let srf = sr as f32;
        Prefilter {
            sr: srf,
            hp: highpass.then(|| [Biquad::highpass(srf, 80.0, 0.5412), Biquad::highpass(srf, 80.0, 1.3066)]),
            lp: highpass.then(|| Biquad::lowpass(srf, lowpass_cutoff(srf), 0.7071)),
            notches: Vec::new(),
            hum: hum_removal.then(|| HumDetector::new(srf)),
            hum_freqs: Vec::new(),
        }
    }

    /// Filter one sample.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        if let Some(det) = &mut self.hum {
            if let Some(state) = det.push(x) {
                self.hum_freqs = state.map(|r| r.freqs).unwrap_or_default();
                self.notches = self.hum_freqs.iter().map(|&f| notch_for(self.sr, f)).collect();
            }
        }
        let mut y = x;
        if let Some(hp) = &mut self.hp {
            let t = hp[0].process(y);
            y = hp[1].process(t);
        }
        for n in self.notches.iter_mut() {
            y = n.process(y);
        }
        if let Some(lp) = &mut self.lp {
            y = lp.process(y);
        }
        y
    }

    /// Hum frequencies currently being notched (empty when no hum is detected).
    pub fn hum_frequencies(&self) -> &[f32] {
        &self.hum_freqs
    }
}

/// Offline, zero-phase version of the front end. Detects hum over the whole
/// signal first. Returns the notched hum frequencies.
pub fn zero_phase_prefilter(x: &mut [f32], sr: u32, highpass: bool, hum_removal: bool) -> Vec<f32> {
    let srf = sr as f32;
    let hum = if hum_removal { HumDetector::detect_offline(srf, x) } else { None };
    let mut chain = Vec::new();
    if highpass {
        // forward+backward 2nd-order Butterworth = 4th-order magnitude, zero phase
        chain.push(Biquad::highpass(srf, 80.0, 0.7071));
        chain.push(Biquad::lowpass(srf, lowpass_cutoff(srf), 0.7071));
    }
    let freqs = hum.map(|h| h.freqs).unwrap_or_default();
    for &f in &freqs {
        chain.push(notch_for(srf, f));
    }
    filtfilt(&chain, x, (sr / 10) as usize);
    freqs
}

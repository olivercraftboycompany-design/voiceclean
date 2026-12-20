//! Noise power spectral density estimation: MCRA (Cohen & Berdugo, 2001).
//!
//! Minima-controlled recursive averaging: a speech-presence probability is
//! derived per bin from the ratio of the smoothed power to its running
//! minimum, and the noise estimate is only updated where speech is unlikely.
//! Adapts to slowly changing noise (fans, heaters, air handling) in ~1–2 s.

#[derive(Clone, Debug)]
pub(crate) struct Mcra {
    s: Vec<f32>,
    smin: Vec<f32>,
    stmp: Vec<f32>,
    p: Vec<f32>,
    sf: Vec<f32>,
    pub lambda: Vec<f32>,
    l: usize,
    count: usize,
    pub init: bool,
}

const ALPHA_S: f32 = 0.8;
const ALPHA_D: f32 = 0.95;
const ALPHA_P: f32 = 0.2;
const DELTA: f32 = 5.0;

impl Mcra {
    /// `nb` bins, minimum-search window of `l` frames.
    pub fn new(nb: usize, l: usize) -> Mcra {
        Mcra {
            s: vec![0.0; nb],
            smin: vec![0.0; nb],
            stmp: vec![0.0; nb],
            p: vec![0.0; nb],
            sf: vec![0.0; nb],
            lambda: vec![0.0; nb],
            l: l.max(8),
            count: 0,
            init: false,
        }
    }

    /// Start from a known noise spectrum (e.g. measured offline).
    pub fn prime(&mut self, noise: &[f32]) {
        for k in 0..self.lambda.len() {
            let v = noise[k].max(1e-20);
            self.lambda[k] = v;
            self.s[k] = v;
            self.smin[k] = v;
            self.stmp[k] = v;
            self.p[k] = 0.0;
        }
        self.count = 0;
        self.init = true;
    }

    pub fn update(&mut self, pow: &[f32]) {
        if !self.init {
            self.prime(pow);
            return;
        }
        let nb = pow.len();
        for k in 0..nb {
            let a = pow[k.saturating_sub(1)];
            let c = pow[(k + 1).min(nb - 1)];
            self.sf[k] = 0.25 * a + 0.5 * pow[k] + 0.25 * c;
        }
        self.count += 1;
        let reset = self.count >= self.l;
        for k in 0..nb {
            self.s[k] = ALPHA_S * self.s[k] + (1.0 - ALPHA_S) * self.sf[k];
            self.smin[k] = self.smin[k].min(self.s[k]);
            self.stmp[k] = self.stmp[k].min(self.s[k]);
            if reset {
                self.smin[k] = self.stmp[k].min(self.s[k]);
                self.stmp[k] = self.s[k];
            }
            let ind = if self.s[k] > DELTA * self.smin[k].max(1e-20) { 1.0 } else { 0.0 };
            self.p[k] = ALPHA_P * self.p[k] + (1.0 - ALPHA_P) * ind;
            let ad = ALPHA_D + (1.0 - ALPHA_D) * self.p[k];
            self.lambda[k] = (ad * self.lambda[k] + (1.0 - ad) * pow[k]).max(1e-20);
        }
        if reset {
            self.count = 0;
        }
    }
}

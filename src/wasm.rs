//! WebAssembly bindings (built with `wasm-pack build --target web`).

use crate::{Cleaner, Options, Strength, VoiceProfile};
use wasm_bindgen::prelude::*;

fn make_opts(strength: Option<String>, transients: Option<bool>) -> Result<Options, JsError> {
    make_opts2(strength, transients, None, None)
}

fn make_opts2(strength: Option<String>, transients: Option<bool>, enhance: Option<bool>, demuffle: Option<f32>) -> Result<Options, JsError> {
    let mut o = Options::default();
    if let Some(e) = enhance {
        o.enhance = e;
    }
    if let Some(d) = demuffle {
        o.demuffle_strength = d.clamp(0.0, 1.0);
    }
    if let Some(s) = strength {
        o.strength = s.parse::<Strength>().map_err(|e| JsError::new(&e.to_string()))?;
    }
    if let Some(t) = transients {
        o.transients = t;
    }
    Ok(o)
}

/// Clean a mono Float32Array offline. `strength`: "gentle" | "normal" | "max".
/// `enhance` (default true): de-muffle EQ, dereverb, AGC. `demuffle`: 0..1 (default 0.6).
#[wasm_bindgen(js_name = clean)]
pub fn clean_js(
    samples: &[f32],
    sample_rate: u32,
    strength: Option<String>,
    transients: Option<bool>,
    enhance: Option<bool>,
    demuffle: Option<f32>,
) -> Result<Vec<f32>, JsError> {
    let o = make_opts2(strength, transients, enhance, demuffle)?;
    crate::try_clean(samples, sample_rate, &o).map_err(|e| JsError::new(&e.to_string()))
}

/// Same as `clean`, locked to a learned voice profile.
#[wasm_bindgen(js_name = cleanWithProfile)]
pub fn clean_with_profile_js(
    samples: &[f32],
    sample_rate: u32,
    profile: &JsVoiceProfile,
    strength: Option<String>,
    transients: Option<bool>,
) -> Result<Vec<f32>, JsError> {
    let mut o = make_opts(strength, transients)?;
    o.voice_profile = Some(profile.inner.clone());
    crate::try_clean(samples, sample_rate, &o).map_err(|e| JsError::new(&e.to_string()))
}

/// Library version.
#[wasm_bindgen(js_name = version)]
pub fn version_js() -> String {
    crate::VERSION.to_string()
}

/// Streaming cleaner for real-time use (e.g. inside an AudioWorklet).
#[wasm_bindgen(js_name = Cleaner)]
pub struct JsCleaner {
    inner: Cleaner,
}

#[wasm_bindgen(js_class = Cleaner)]
impl JsCleaner {
    #[wasm_bindgen(constructor)]
    pub fn new(sample_rate: u32, strength: Option<String>, transients: Option<bool>, lookahead_ms: Option<f32>) -> Result<JsCleaner, JsError> {
        crate::check_rate(sample_rate).map_err(|e| JsError::new(&e.to_string()))?;
        let mut o = make_opts(strength, transients)?;
        if let Some(l) = lookahead_ms {
            o.lookahead_ms = l;
        }
        Ok(JsCleaner { inner: Cleaner::new(sample_rate, o) })
    }
    /// Process a chunk; returns the same number of samples.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        self.inner.process(input)
    }
    /// Process into an existing Float32Array of the same length.
    #[wasm_bindgen(js_name = processInto)]
    pub fn process_into(&mut self, input: &[f32], output: &mut [f32]) {
        let n = input.len().min(output.len());
        self.inner.process_into(&input[..n], &mut output[..n]);
    }
    /// Delay in samples.
    #[wasm_bindgen(getter)]
    pub fn latency(&self) -> usize {
        self.inner.latency_samples()
    }
    #[wasm_bindgen(js_name = setBypass)]
    pub fn set_bypass(&mut self, on: bool) {
        self.inner.set_bypass(on);
    }
    #[wasm_bindgen(js_name = setStrength)]
    pub fn set_strength(&mut self, strength: String) -> Result<(), JsError> {
        let s = strength.parse::<Strength>().map_err(|e| JsError::new(&e.to_string()))?;
        self.inner.set_strength(s);
        Ok(())
    }
    #[wasm_bindgen(js_name = setEnhance)]
    pub fn set_enhance(&mut self, on: bool) {
        self.inner.set_enhance(on);
    }
    #[wasm_bindgen(js_name = setDemuffleStrength)]
    pub fn set_demuffle_strength(&mut self, s: f32) {
        self.inner.set_demuffle_strength(s);
    }
    #[wasm_bindgen(js_name = setTransients)]
    pub fn set_transients(&mut self, on: bool) {
        self.inner.set_transients(on);
    }
    #[wasm_bindgen(js_name = setVoiceProfile)]
    pub fn set_voice_profile(&mut self, profile: Option<JsVoiceProfile>) {
        self.inner.set_voice_profile(profile.map(|p| p.inner));
    }
}

/// "Lock to my voice" profile.
#[wasm_bindgen(js_name = VoiceProfile)]
pub struct JsVoiceProfile {
    inner: VoiceProfile,
}

#[wasm_bindgen(js_class = VoiceProfile)]
impl JsVoiceProfile {
    /// Learn from 3–5 s of the main speaker talking alone.
    pub fn learn(samples: &[f32], sample_rate: u32) -> Result<JsVoiceProfile, JsError> {
        VoiceProfile::learn(samples, sample_rate).map(|inner| JsVoiceProfile { inner }).map_err(|e| JsError::new(&e.to_string()))
    }
    #[wasm_bindgen(js_name = fromText)]
    pub fn from_text(text: &str) -> Result<JsVoiceProfile, JsError> {
        VoiceProfile::from_text(text).map(|inner| JsVoiceProfile { inner }).map_err(|e| JsError::new(&e.to_string()))
    }
    #[wasm_bindgen(js_name = toText)]
    pub fn to_text(&self) -> String {
        self.inner.to_text()
    }
    #[wasm_bindgen(getter, js_name = f0Low)]
    pub fn f0_low(&self) -> f32 {
        self.inner.f0_low
    }
    #[wasm_bindgen(getter, js_name = f0High)]
    pub fn f0_high(&self) -> f32 {
        self.inner.f0_high
    }
}

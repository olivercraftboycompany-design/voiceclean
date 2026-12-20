//! C ABI. See `include/voiceclean.h`. All functions are panic-safe: a Rust
//! panic is caught and reported as an error code / NULL.

use crate::{Cleaner, Options, Strength, VoiceProfile};
use std::os::raw::{c_char, c_int};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Options as seen from C. Use `vc_options_default` to fill it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct VcOptions {
    /// 0 = gentle, 1 = normal, 2 = max
    pub strength: c_int,
    pub transients: c_int,
    pub hum_removal: c_int,
    pub highpass: c_int,
    pub noise_reduction: c_int,
    pub harmonic_boost: c_int,
    pub voice_gate: c_int,
    /// 0 = MMSE-LSA, 1 = Wiener
    pub estimator: c_int,
    pub lookahead_ms: f32,
    /// 1 = voice enhancement (de-muffle EQ, dereverb, AGC, limiter)
    pub enhance: c_int,
    /// 0.0 .. 1.0
    pub demuffle_strength: f32,
}

/// Opaque streaming cleaner.
pub struct VcCleaner(Cleaner);
/// Opaque voice profile.
pub struct VcProfile(VoiceProfile);

pub const VC_OK: c_int = 0;
pub const VC_ERR_ARG: c_int = -1;
pub const VC_ERR_RATE: c_int = -2;
pub const VC_ERR_PANIC: c_int = -3;

impl From<&VcOptions> for Options {
    fn from(o: &VcOptions) -> Options {
        Options {
            strength: match o.strength {
                0 => Strength::Gentle,
                2 => Strength::Max,
                _ => Strength::Normal,
            },
            transients: o.transients != 0,
            hum_removal: o.hum_removal != 0,
            highpass: o.highpass != 0,
            noise_reduction: o.noise_reduction != 0,
            harmonic_boost: o.harmonic_boost != 0,
            voice_gate: o.voice_gate != 0,
            estimator: if o.estimator == 1 { crate::Estimator::Wiener } else { crate::Estimator::LogMmse },
            voice_profile: None,
            enhance: o.enhance != 0,
            demuffle_strength: o.demuffle_strength,
            lookahead_ms: o.lookahead_ms,
        }
    }
}

unsafe fn opts_from(opts: *const VcOptions, profile: *const VcProfile) -> Options {
    let mut o = if opts.is_null() { Options::default() } else { Options::from(&*opts) };
    if !profile.is_null() {
        o.voice_profile = Some((*profile).0.clone());
    }
    o
}

/// Fill `out` with the default options.
#[no_mangle]
pub unsafe extern "C" fn vc_options_default(out: *mut VcOptions) {
    if out.is_null() {
        return;
    }
    let d = Options::default();
    *out = VcOptions {
        strength: 1,
        transients: d.transients as c_int,
        hum_removal: d.hum_removal as c_int,
        highpass: d.highpass as c_int,
        noise_reduction: d.noise_reduction as c_int,
        harmonic_boost: d.harmonic_boost as c_int,
        voice_gate: d.voice_gate as c_int,
        estimator: 0,
        lookahead_ms: d.lookahead_ms,
        enhance: d.enhance as c_int,
        demuffle_strength: d.demuffle_strength,
    };
}

/// Library version string (static, do not free).
#[no_mangle]
pub extern "C" fn vc_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr() as *const c_char
}

/// Offline clean of `len` mono samples into `output` (same length).
/// `opts` and `profile` may be NULL. Returns VC_OK or a negative error.
#[no_mangle]
pub unsafe extern "C" fn vc_clean(
    input: *const f32,
    len: usize,
    sample_rate: u32,
    opts: *const VcOptions,
    profile: *const VcProfile,
    output: *mut f32,
) -> c_int {
    if (input.is_null() || output.is_null()) && len > 0 {
        return VC_ERR_ARG;
    }
    if crate::check_rate(sample_rate).is_err() {
        return VC_ERR_RATE;
    }
    if len == 0 {
        return VC_OK;
    }
    let r = catch_unwind(AssertUnwindSafe(|| {
        let o = opts_from(opts, profile);
        let x = std::slice::from_raw_parts(input, len);
        let y = crate::clean(x, sample_rate, &o);
        std::slice::from_raw_parts_mut(output, len).copy_from_slice(&y);
    }));
    if r.is_ok() {
        VC_OK
    } else {
        VC_ERR_PANIC
    }
}

/// Create a streaming cleaner. Returns NULL on bad sample rate.
#[no_mangle]
pub unsafe extern "C" fn vc_cleaner_new(sample_rate: u32, opts: *const VcOptions, profile: *const VcProfile) -> *mut VcCleaner {
    if crate::check_rate(sample_rate).is_err() {
        return std::ptr::null_mut();
    }
    match catch_unwind(AssertUnwindSafe(|| Cleaner::new(sample_rate, opts_from(opts, profile)))) {
        Ok(c) => Box::into_raw(Box::new(VcCleaner(c))),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Process `len` samples (any chunk size); writes `len` samples to `output`.
#[no_mangle]
pub unsafe extern "C" fn vc_cleaner_process(c: *mut VcCleaner, input: *const f32, output: *mut f32, len: usize) -> c_int {
    if c.is_null() || ((input.is_null() || output.is_null()) && len > 0) {
        return VC_ERR_ARG;
    }
    if len == 0 {
        return VC_OK;
    }
    let r = catch_unwind(AssertUnwindSafe(|| {
        let x = std::slice::from_raw_parts(input, len);
        let y = std::slice::from_raw_parts_mut(output, len);
        (*c).0.process_into(x, y);
    }));
    if r.is_ok() {
        VC_OK
    } else {
        VC_ERR_PANIC
    }
}

/// Latency of the streaming cleaner in samples.
#[no_mangle]
pub unsafe extern "C" fn vc_cleaner_latency(c: *const VcCleaner) -> usize {
    if c.is_null() {
        0
    } else {
        (*c).0.latency_samples()
    }
}

/// A/B bypass (1 = output untouched input with the same latency).
#[no_mangle]
pub unsafe extern "C" fn vc_cleaner_set_bypass(c: *mut VcCleaner, on: c_int) {
    if !c.is_null() {
        (*c).0.set_bypass(on != 0);
    }
}

/// Free a cleaner (NULL is fine).
#[no_mangle]
pub unsafe extern "C" fn vc_cleaner_free(c: *mut VcCleaner) {
    if !c.is_null() {
        drop(Box::from_raw(c));
    }
}

/// Learn a voice profile from 3–5 s of the main speaker alone. NULL on failure.
#[no_mangle]
pub unsafe extern "C" fn vc_profile_learn(input: *const f32, len: usize, sample_rate: u32) -> *mut VcProfile {
    if input.is_null() || len == 0 {
        return std::ptr::null_mut();
    }
    let x = std::slice::from_raw_parts(input, len);
    match catch_unwind(AssertUnwindSafe(|| VoiceProfile::learn(x, sample_rate))) {
        Ok(Ok(p)) => Box::into_raw(Box::new(VcProfile(p))),
        _ => std::ptr::null_mut(),
    }
}

/// Free a profile (NULL is fine).
#[no_mangle]
pub unsafe extern "C" fn vc_profile_free(p: *mut VcProfile) {
    if !p.is_null() {
        drop(Box::from_raw(p));
    }
}

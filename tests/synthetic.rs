//! Quality tests on synthetic signals. Run with:
//!   cargo test --release -- --nocapture --test-threads=1
//! Lines starting with `RESULT|` are the numbers reported in TEST_RESULTS.md.
//! SNR tests run with `enhance` off (they measure the denoiser); the
//! enhancement stage has its own tests at the end.

mod common;
use common::*;
use voiceclean::*;

struct M {
    in_snr: f32,
    out_snr: f32,
    in_seg: f32,
    out_seg: f32,
    pause_db: f32,
}

fn reference(clean: &[f32], sr: u32) -> Vec<f32> {
    // the fixed linear front end (80 Hz HPF + LPF, zero-phase) applied to the clean
    // signal, so the metric doesn't punish removing sub-80 Hz content
    let mut r = clean.to_vec();
    zero_phase_prefilter(&mut r, sr, true, false);
    r
}

fn eval(name: &str, sr: u32, clean_sig: &[f32], noisy: &[f32], y: &[f32], refd: &[f32]) -> M {
    assert_sane(y);
    let m = M {
        in_snr: snr(clean_sig, noisy),
        out_snr: snr(refd, y),
        in_seg: seg_snr(clean_sig, noisy, sr),
        out_seg: seg_snr(refd, y, sr),
        pause_db: pause_reduction(clean_sig, noisy, y, sr),
    };
    println!(
        "RESULT|{name}|{sr}|{:.2}|{:.2}|{:+.2}|{:.2}|{:.2}|{:+.2}|{:.1}",
        m.in_snr,
        m.out_snr,
        m.out_snr - m.in_snr,
        m.in_seg,
        m.out_seg,
        m.out_seg - m.in_seg,
        m.pause_db
    );
    m
}

fn offline(name: &str, sr: u32, clean_sig: &[f32], noisy: &[f32], opts: &Options) -> M {
    let y = clean(noisy, sr, opts);
    assert_eq!(y.len(), noisy.len());
    let r = reference(clean_sig, sr);
    eval(name, sr, clean_sig, noisy, &y, &r)
}

/// Denoise-only options at a strength (enhancement changes level/tone, so
/// waveform SNR is measured with it off; it has its own tests below).
fn dn(s: Strength) -> Options {
    Options { enhance: false, ..Options::with_strength(s) }
}

fn target(sr: u32, dur: f32) -> Vec<f32> {
    speech(sr, dur, 100.0, 150.0, 7, &VOWELS_A, 0.3)
}

// ---------------------------------------------------------------- correctness

#[test]
fn stft_perfect_reconstruction_streaming() {
    for &sr in &[8_000u32, 16_000, 44_100, 48_000] {
        let mut r = Rng::new(1);
        let x: Vec<f32> = (0..sr as usize).map(|_| 0.1 * r.gauss()).collect();
        let mut c = Cleaner::new(sr, Options::passthrough());
        let lat = c.latency_samples();
        let mut y = c.process(&x);
        y.extend(c.flush());
        let err = (0..x.len()).map(|i| (y[i + lat] - x[i]).abs()).fold(0.0f32, f32::max);
        println!("RESULT_PR|{sr}|latency {lat} samples ({:.1} ms)|max err {err:.2e}", lat as f32 * 1000.0 / sr as f32);
        assert!(err < 1e-4, "WOLA reconstruction error {err} at {sr}");
    }
}

#[test]
fn offline_passthrough_is_identity() {
    let sr = 16_000;
    let mut r = Rng::new(2);
    let x: Vec<f32> = (0..20_000).map(|_| 0.1 * r.gauss()).collect();
    let y = clean(&x, sr, &Options::passthrough());
    let err = x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(err < 1e-4, "offline identity error {err}");
}

#[test]
fn bypass_outputs_delayed_input() {
    let sr = 48_000;
    let mut r = Rng::new(3);
    let x: Vec<f32> = (0..10_000).map(|_| 0.3 * r.gauss()).collect();
    let mut c = Cleaner::new(sr, Options::default());
    c.set_bypass(true);
    let lat = c.latency_samples();
    let y = c.process(&x);
    for i in 0..x.len() - lat {
        assert_eq!(y[i + lat], x[i]);
    }
}

#[test]
fn streaming_is_chunk_size_invariant() {
    let sr = 16_000;
    let (s, m) = mix(&target(sr, 2.0), &fan_noise(sr, 32_000, 5), 5.0);
    let _ = s;
    let run = |chunk: usize| {
        let mut c = Cleaner::new(sr, Options::default());
        let mut y = Vec::new();
        for ch in m.chunks(chunk) {
            y.extend(c.process(ch));
        }
        y
    };
    let a = run(1);
    let b = run(7);
    let d = run(480);
    assert_eq!(a, b);
    assert_eq!(a, d);
}

#[test]
fn silence_and_garbage_input_are_safe() {
    let sr = 16_000;
    let z = vec![0.0f32; 16_000];
    let y = clean(&z, sr, &Options::with_strength(Strength::Max));
    assert_sane(&y);
    assert!(y.iter().all(|v| v.abs() < 1e-6));
    // full-scale square wave with NaN/inf sprinkled in
    let mut x: Vec<f32> = (0..16_000).map(|i| if (i / 40) % 2 == 0 { 1.0 } else { -1.0 }).collect();
    x[100] = f32::NAN;
    x[5000] = f32::INFINITY;
    x[9000] = f32::NEG_INFINITY;
    for s in [Strength::Gentle, Strength::Normal, Strength::Max] {
        assert_sane(&clean(&x, sr, &Options::with_strength(s)));
        let mut c = Cleaner::new(sr, Options::with_strength(s));
        assert_sane(&c.process(&x));
    }
    // unsupported rate -> unchanged, and try_clean errors
    assert_eq!(clean(&x[..10], 4000, &Options::default()), x[..10].to_vec());
    assert!(try_clean(&x[..10], 4000, &Options::default()).is_err());
    assert!(clean(&[], 16_000, &Options::default()).is_empty());
}

#[test]
fn hum_detector_finds_50_and_60() {
    for &(sr, base) in &[(16_000u32, 60.0f32), (48_000, 50.0)] {
        let n = sr as usize * 3;
        let (_, m) = mix(&target(sr, 3.0), &hum(sr, n, base), 0.0);
        let rep = HumDetector::detect_offline(sr as f32, &m).expect("hum not detected");
        assert_eq!(rep.base, base);
        println!("RESULT_HUM|{sr}|base {base} Hz|notches {:?}", rep.freqs);
    }
    // no false alarm on speech + fan noise
    let sr = 16_000;
    let (_, m) = mix(&target(sr, 3.0), &fan_noise(sr, 48_000, 9), 10.0);
    assert!(HumDetector::detect_offline(sr as f32, &m).is_none());
}

// ---------------------------------------------------------------- quality

#[test]
fn a_fan_noise() {
    for &sr in &[16_000u32, 48_000] {
        let dur = 6.0;
        let s = target(sr, dur);
        let (s, m) = mix(&s, &fan_noise(sr, s.len(), 11), 5.0);
        let r = offline("fan (5 dB)", sr, &s, &m, &Options::denoise_only());
        assert!(r.out_snr - r.in_snr > 3.0, "fan: SNR gain too small");
        assert!(r.out_seg - r.in_seg > 3.0, "fan: segSNR gain too small");
        assert!(r.pause_db > 10.0, "fan: pauses not quieter");
    }
    // low-SNR case
    let sr = 16_000;
    let s = target(sr, 6.0);
    let (s, m) = mix(&s, &fan_noise(sr, s.len(), 12), 0.0);
    let r = offline("fan (0 dB)", sr, &s, &m, &Options::denoise_only());
    assert!(r.out_snr - r.in_snr > 3.0);
}

#[test]
fn a_fan_noise_streaming() {
    let sr = 16_000;
    let s = target(sr, 6.0);
    let (s, m) = mix(&s, &fan_noise(sr, s.len(), 11), 5.0);
    let mut c = Cleaner::new(sr, Options::denoise_only());
    let lat = c.latency_samples();
    let mut y = Vec::new();
    for ch in m.chunks(160) {
        y.extend(c.process(ch));
    }
    y.extend(c.flush());
    y.drain(..lat);
    y.truncate(m.len());
    // reference: clean through the same causal front end
    let mut pf = Prefilter::new(sr, true, false);
    let r: Vec<f32> = s.iter().map(|&v| pf.process(v)).collect();
    let res = eval("fan (5 dB) streaming", sr, &s, &m, &y, &r);
    assert!(res.out_snr - res.in_snr > 2.0);
    assert!(res.out_seg - res.in_seg > 2.0);
}

#[test]
fn b_hum_60hz() {
    let sr = 16_000;
    let s = target(sr, 6.0);
    let n = s.len();
    let floor = fan_noise(sr, n, 21);
    let h = hum(sr, n, 60.0);
    let pf = power(&floor);
    let ph = power(&h);
    let noise: Vec<f32> = h.iter().zip(&floor).map(|(a, b)| a + b * (ph / pf).sqrt() * 0.05).collect();
    let (s, m) = mix(&s, &noise, 0.0);
    let r = offline("hum 60 Hz (0 dB)", sr, &s, &m, &Options::denoise_only());
    assert!(r.out_snr - r.in_snr > 6.0, "hum: SNR gain too small");
    let r2 = offline("hum 60 Hz (0 dB), hum notch off", sr, &s, &m, &Options { hum_removal: false, ..Options::denoise_only() });
    assert!(r.out_snr > r2.out_snr, "the notch should help");
}

#[test]
fn c_impacts() {
    for &sr in &[16_000u32, 48_000] {
        let s = target(sr, 6.0);
        let n = s.len();
        let (imp, _) = impacts(sr, n, 31);
        let floor = fan_noise(sr, n, 32);
        let k = (power(&s) / power(&floor) / 10f32.powf(2.5)).sqrt(); // floor at 25 dB SNR
        let noise_scale = (power(&s) / power(&imp)).sqrt(); // impacts at 0 dB SNR
        let noise: Vec<f32> = imp.iter().zip(&floor).map(|(a, b)| a * noise_scale + b * k).collect();
        let (s, m) = mix(&s, &noise, 0.0);
        let on = offline("impacts (0 dB) transients ON", sr, &s, &m, &Options::denoise_only());
        let off = offline("impacts (0 dB) transients OFF", sr, &s, &m, &Options { transients: false, ..Options::denoise_only() });
        // Measured: +4.5 dB @16 kHz, +2.1 dB @48 kHz (that mix has two long clangs
        // ringing under speech, the hardest case). Thresholds leave a small margin.
        assert!(on.out_snr - on.in_snr > 1.5, "impacts: SNR gain too small");
        assert!(on.out_seg - on.in_seg > 2.0, "impacts: segSNR gain too small");
        assert!(on.out_snr > off.out_snr + 1.0, "transient suppressor should add >1 dB");
        assert!(on.pause_db > 4.0, "impacts in pauses should be attenuated");
    }
}

#[test]
fn d_second_voice() {
    let sr = 16_000;
    let dur = 8.0;
    let s = target(sr, dur);
    let other = speech(sr, dur, 210.0, 270.0, 99, &VOWELS_B, 0.55);
    let n = s.len();
    let floor = fan_noise(sr, n, 41);
    let k = (power(&other) / power(&floor) / 10f32.powf(3.0)).sqrt();
    let noise: Vec<f32> = other.iter().zip(&floor).map(|(a, b)| a + b * k).collect();
    let (s, m) = mix(&s, &noise, 3.0);
    // calibration: 4 s of the main speaker alone (different seed = different words)
    let calib = speech(sr, 4.0, 100.0, 150.0, 1234, &VOWELS_A, 0.2);
    let prof = VoiceProfile::learn(&calib, sr).expect("profile");
    println!("RESULT_PROFILE|F0 {:.1}-{:.1} Hz, median {:.1}", prof.f0_low, prof.f0_high, prof.f0_median);
    let plain = offline("2nd voice (+3 dB), no profile", sr, &s, &m, &Options::denoise_only());
    let locked = offline(
        "2nd voice (+3 dB), voice lock",
        sr,
        &s,
        &m,
        &Options { voice_profile: Some(prof.clone()), ..Options::denoise_only() },
    );
    let lmax = offline(
        "2nd voice (+3 dB), voice lock, max",
        sr,
        &s,
        &m,
        &Options { voice_profile: Some(prof), ..dn(Strength::Max) },
    );
    assert!(locked.out_snr - locked.in_snr > 1.5, "voice lock: SNR gain too small");
    assert!(locked.out_snr > plain.out_snr + 0.5, "voice lock should beat no-profile");
    assert!(lmax.out_snr > plain.out_snr);
}

#[test]
fn clean_speech_is_preserved() {
    let sr = 16_000;
    let s = target(sr, 6.0);
    let floor = fan_noise(sr, s.len(), 51);
    let (s, m) = mix(&s, &floor, 35.0);
    let r = offline("clean speech (35 dB)", sr, &s, &m, &Options::denoise_only());
    assert!(r.out_snr > 10.0, "clean speech damaged too much: {}", r.out_snr);
    let g = offline("clean speech (35 dB), gentle", sr, &s, &m, &dn(Strength::Gentle));
    assert!(g.out_snr > 12.0);
}

#[test]
fn strength_orders_noise_reduction() {
    let sr = 16_000;
    let s = target(sr, 6.0);
    let (s, m) = mix(&s, &fan_noise(sr, s.len(), 61), 5.0);
    let g = offline("fan (5 dB) gentle", sr, &s, &m, &dn(Strength::Gentle));
    let nn = offline("fan (5 dB) normal", sr, &s, &m, &dn(Strength::Normal));
    let x = offline("fan (5 dB) max", sr, &s, &m, &dn(Strength::Max));
    assert!(g.pause_db < nn.pause_db && nn.pause_db < x.pause_db);
    let w = offline("fan (5 dB) wiener", sr, &s, &m, &Options { estimator: Estimator::Wiener, ..Options::denoise_only() });
    assert!(w.out_snr > w.in_snr);
}

#[test]
fn profile_learning_and_roundtrip() {
    let sr = 16_000;
    let calib = speech(sr, 4.0, 100.0, 150.0, 77, &VOWELS_A, 0.2);
    let p = VoiceProfile::learn(&calib, sr).unwrap();
    assert!(p.f0_low < 105.0 && p.f0_high > 145.0, "range {}..{}", p.f0_low, p.f0_high);
    assert!(!p.contains_f0(230.0));
    let t = p.to_text();
    let q = VoiceProfile::from_text(&t).unwrap();
    assert!((q.f0_low - p.f0_low).abs() < 0.01 && q.envelope.len() == p.envelope.len());
    assert!(VoiceProfile::from_text("nope").is_err());
    assert!(matches!(VoiceProfile::learn(&vec![0.0; 16_000], sr), Err(Error::NotEnoughVoice(_))));
}

#[test]
fn c_abi_roundtrip() {
    use voiceclean::capi::*;
    let sr = 16_000u32;
    let s = target(sr, 2.0);
    let (_, m) = mix(&s, &fan_noise(sr, s.len(), 71), 5.0);
    unsafe {
        let mut o = std::mem::zeroed::<VcOptions>();
        vc_options_default(&mut o);
        assert_eq!(o.strength, 1);
        let mut out = vec![0.0f32; m.len()];
        assert_eq!(vc_clean(m.as_ptr(), m.len(), sr, &o, std::ptr::null(), out.as_mut_ptr()), VC_OK);
        assert_eq!(out, clean(&m, sr, &Options::default()));
        assert_eq!(vc_clean(m.as_ptr(), m.len(), 1000, &o, std::ptr::null(), out.as_mut_ptr()), VC_ERR_RATE);
        let c = vc_cleaner_new(sr, &o, std::ptr::null());
        assert!(!c.is_null());
        assert_eq!(vc_cleaner_latency(c), Cleaner::new(sr, Options::default()).latency_samples());
        assert_eq!(vc_cleaner_process(c, m.as_ptr(), out.as_mut_ptr(), m.len()), VC_OK);
        assert_sane(&out);
        vc_cleaner_free(c);
        let p = vc_profile_learn(s.as_ptr(), s.len(), sr);
        assert!(!p.is_null());
        vc_profile_free(p);
    }
}

// ---------------------------------------------------------------- all voices + enhancement

/// Band energy ratio E[f_lo, f_hi] / E[100 Hz, min(8 kHz, nyq)] via averaged FFT frames.
fn band_ratio(x: &[f32], sr: u32, f_lo: f32, f_hi: f32) -> f32 {
    use rustfft::{num_complex::Complex32, FftPlanner};
    let n = 1024;
    let fft = FftPlanner::new().plan_fft_forward(n);
    let mut acc = vec![0.0f64; n / 2 + 1];
    let mut buf = vec![Complex32::new(0.0, 0.0); n];
    let mut i = 0;
    while i + n <= x.len() {
        for j in 0..n {
            let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * j as f32 / n as f32).cos();
            buf[j] = Complex32::new(x[i + j] * w, 0.0);
        }
        fft.process(&mut buf);
        for k in 0..=n / 2 {
            acc[k] += buf[k].norm_sqr() as f64;
        }
        i += n / 2;
    }
    let hz = sr as f32 / n as f32;
    let sum = |a: f32, b: f32| (0..=n / 2).filter(|&k| (k as f32 * hz) >= a && (k as f32 * hz) < b).map(|k| acc[k]).sum::<f64>();
    let top = (0.45 * sr as f32).min(8000.0);
    (sum(f_lo, f_hi) / sum(100.0, top).max(1e-20)) as f32
}

/// Scale-invariant SNR (dB): SNR after the best single gain on `est`.
fn si_snr(reference: &[f32], est: &[f32]) -> f32 {
    let n = reference.len().min(est.len());
    let dot: f64 = (0..n).map(|i| reference[i] as f64 * est[i] as f64).sum();
    let ee: f64 = (0..n).map(|i| (est[i] as f64).powi(2)).sum();
    let a = (dot / ee.max(1e-20)) as f32;
    let scaled: Vec<f32> = est.iter().map(|v| v * a).collect();
    snr(reference, &scaled)
}

#[test]
fn all_voices_are_kept_by_default() {
    // two different talkers + fan noise, no profile: both voices are signal
    let sr = 16_000;
    let a = target(sr, 8.0);
    let b = speech(sr, 8.0, 200.0, 260.0, 99, &VOWELS_B, 0.55);
    let both: Vec<f32> = a.iter().zip(&b).map(|(x, y)| x + 0.8 * y).collect();
    let (both, m) = mix(&both, &fan_noise(sr, both.len(), 81), 5.0);
    let r = offline("two voices + fan (5 dB), both kept", sr, &both, &m, &Options::denoise_only());
    assert!(r.out_snr - r.in_snr > 4.0, "both voices should come through cleaner");
    // the higher voice must not be treated as noise: its own energy survives
    let y = clean(&m, sr, &Options::denoise_only());
    let mut bref = b.clone();
    zero_phase_prefilter(&mut bref, sr, true, false);
    let bk: Vec<f32> = bref.iter().map(|v| v * 0.8 * (both[0..].len() as f32 / both.len() as f32)).collect();
    let corr: f64 = (0..y.len()).map(|i| y[i] as f64 * bk[i] as f64).sum::<f64>()
        / (bk.iter().map(|v| (*v as f64).powi(2)).sum::<f64>().sqrt() * y.iter().map(|v| (*v as f64).powi(2)).sum::<f64>().sqrt());
    println!("RESULT_VOICES|second voice correlation with output {corr:.3}");
    assert!(corr > 0.3, "second voice lost (corr {corr})");
}

#[test]
fn enhance_demuffles_lowpassed_speech() {
    let sr = 16_000;
    let s = target(sr, 8.0);
    // muffle: 4th-order low-pass at 1.2 kHz (talking through a blanket / phone in pocket)
    let mut lp1 = Biquad::lowpass(sr as f32, 1200.0, 0.5412);
    let mut lp2 = Biquad::lowpass(sr as f32, 1200.0, 1.3066);
    let muffled: Vec<f32> = s.iter().map(|&v| lp2.process(lp1.process(v))).collect();
    let (_, m) = mix(&muffled, &fan_noise(sr, muffled.len(), 91), 30.0);
    let on = clean(&m, sr, &Options::default());
    let off = clean(&m, sr, &Options::denoise_only());
    assert_sane(&on);
    let r_in = band_ratio(&m, sr, 2000.0, 5000.0);
    let r_off = band_ratio(&off, sr, 2000.0, 5000.0);
    let r_on = band_ratio(&on, sr, 2000.0, 5000.0);
    let peak = on.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    println!(
        "RESULT_DEMUFFLE|2-5 kHz share: input {:.2} dB, denoise-only {:.2} dB, enhanced {:.2} dB (+{:.1} dB), peak {:.3}",
        10.0 * r_in.log10(),
        10.0 * r_off.log10(),
        10.0 * r_on.log10(),
        10.0 * (r_on / r_in).log10(),
        peak
    );
    assert!(r_on > 2.0 * r_in, "2-5 kHz share should rise by > 3 dB");
    assert!(r_on > r_off * 1.5);
    assert!(peak <= 1.0);
    // strength 0 leaves the tone alone
    let flat = clean(&m, sr, &Options { demuffle_strength: 0.0, ..Options::default() });
    let r_flat = band_ratio(&flat, sr, 2000.0, 5000.0);
    assert!(r_flat < r_on);
}

#[test]
fn enhance_does_not_boost_noise_between_words() {
    let sr = 16_000;
    let s = target(sr, 8.0);
    let (s, m) = mix(&s, &fan_noise(sr, s.len(), 92), 10.0);
    let level = |y: &[f32]| {
        // speech-frame level vs pause level, dB
        let fl = 320;
        let maxs = (0..s.len() / fl).map(|f| s[f * fl..(f + 1) * fl].iter().map(|v| v * v).sum::<f32>()).fold(0.0, f32::max);
        let (mut sp, mut pa, mut ns, mut np) = (0.0f64, 0.0f64, 0, 0);
        for f in 0..s.len() / fl {
            let e: f32 = s[f * fl..(f + 1) * fl].iter().map(|v| v * v).sum();
            let o: f64 = y[f * fl..(f + 1) * fl].iter().map(|v| (*v as f64).powi(2)).sum();
            if e > maxs * 0.01 {
                sp += o;
                ns += 1;
            } else if e < maxs * 1e-6 {
                pa += o;
                np += 1;
            }
        }
        10.0 * ((sp / ns as f64) / (pa / np.max(1) as f64).max(1e-20)).log10()
    };
    let off = clean(&m, sr, &Options::denoise_only());
    let on = clean(&m, sr, &Options::default());
    let (l_off, l_on) = (level(&off), level(&on));
    let si_in = si_snr(&s, &m);
    let si_on = si_snr(&s, &on);
    println!("RESULT_ENH_NOISE|speech-to-pause ratio: denoise-only {l_off:.1} dB, enhanced {l_on:.1} dB | SI-SNR in {si_in:.2} -> enhanced {si_on:.2} dB");
    assert!(l_on > l_off - 3.0, "enhancement should not lift noise relative to speech");
    assert!(si_on > si_in + 2.0, "full default chain should still improve (scale-invariant) SNR");
}

#[test]
fn enhance_agc_levels_quiet_and_loud_speech() {
    let sr = 16_000;
    for &(peak, name) in &[(0.03f32, "quiet"), (0.99, "loud")] {
        let mut s = target(sr, 8.0);
        normalize_peak(&mut s, peak);
        let (s, m) = mix(&s, &fan_noise(sr, s.len(), 93), 25.0);
        let y = clean(&m, sr, &Options::default());
        assert_sane(&y);
        let act = |x: &[f32]| {
            let fl = 320;
            let maxs = (0..s.len() / fl).map(|f| s[f * fl..(f + 1) * fl].iter().map(|v| v * v).sum::<f32>()).fold(0.0, f32::max);
            let (mut acc, mut n) = (0.0f64, 0);
            for f in 0..s.len() / fl {
                let e: f32 = s[f * fl..(f + 1) * fl].iter().map(|v| v * v).sum();
                if e > maxs * 0.01 {
                    acc += x[f * fl..(f + 1) * fl].iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
                    n += fl;
                }
            }
            10.0 * (acc / n as f64).log10()
        };
        let (li, lo) = (act(&m), act(&y));
        let pk = y.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        println!("RESULT_AGC|{name}: active speech {li:.1} dBFS -> {lo:.1} dBFS, output peak {pk:.3}");
        assert!((lo - (-20.0)).abs() < (li - (-20.0)).abs(), "AGC should move speech toward -20 dBFS");
        assert!(pk <= 1.0);
    }
}

#[test]
fn enhance_reduces_late_reverb() {
    let sr = 16_000;
    let s = target(sr, 8.0);
    // synthetic room: exponentially decaying noise tail, T60 = 0.6 s, after 30 ms
    let mut r = Rng::new(5);
    let t60 = 0.6;
    let len = (0.8 * sr as f32) as usize;
    let mut ir = vec![0.0f32; len];
    ir[0] = 1.0;
    for (i, v) in ir.iter_mut().enumerate().skip((0.03 * sr as f32) as usize) {
        let t = i as f32 / sr as f32;
        *v = 0.12 * r.gauss() * 10f32.powf(-3.0 * t / t60);
    }
    // FFT-free convolution on a decimated grid is too slow in debug; do direct but sparse
    let mut wet = vec![0.0f32; s.len()];
    for (i, &x) in s.iter().enumerate() {
        if x == 0.0 {
            continue;
        }
        for (j, &h) in ir.iter().enumerate() {
            if i + j >= wet.len() {
                break;
            }
            wet[i + j] += x * h;
        }
    }
    let (_, m) = mix(&wet, &fan_noise(sr, wet.len(), 94), 35.0);
    // late-reverb energy: output energy in frames where the dry speech is silent,
    // relative to output energy where it is active
    let ratio = |y: &[f32]| {
        let fl = 320;
        let maxs = (0..s.len() / fl).map(|f| s[f * fl..(f + 1) * fl].iter().map(|v| v * v).sum::<f32>()).fold(0.0, f32::max);
        let (mut a, mut b) = (0.0f64, 0.0f64);
        for f in 0..s.len() / fl {
            let e: f32 = s[f * fl..(f + 1) * fl].iter().map(|v| v * v).sum();
            let o: f64 = y[f * fl..(f + 1) * fl].iter().map(|v| (*v as f64).powi(2)).sum();
            if e > maxs * 0.01 {
                a += o;
            } else if e < maxs * 1e-6 {
                b += o;
            }
        }
        10.0 * (a / b.max(1e-20)).log10()
    };
    let opts_noenh = Options { voice_gate: false, ..Options::denoise_only() };
    let opts_enh = Options { voice_gate: false, demuffle_strength: 1.0, ..Options::default() };
    let mut c = Cleaner::new(sr, opts_enh.clone());
    let _ = c.process(&m);
    let off = clean(&m, sr, &opts_noenh);
    let on = clean(&m, sr, &opts_enh);
    let (r_in, r_off, r_on) = (ratio(&m), ratio(&off), ratio(&on));
    println!(
        "RESULT_REVERB|speech-to-tail ratio: input {r_in:.1} dB, denoise-only {r_off:.1} dB, enhanced {r_on:.1} dB (est. T60 {:.2} s, true 0.60 s)",
        c.reverb_time()
    );
    assert_sane(&on);
    assert!(r_on > r_off + 0.5, "dereverb should shorten tails");
}

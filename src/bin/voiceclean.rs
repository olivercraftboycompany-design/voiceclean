//! `voiceclean` command line tool.

use clap::Parser;
use std::process::ExitCode;
use voiceclean::{read_wav, write_wav, Cleaner, Estimator, Options, Strength, VoiceProfile};

#[derive(Parser, Debug)]
#[command(name = "voiceclean", version, about = "Clean up voice recordings with classical DSP (no AI). WAV in, 16-bit WAV out.")]
struct Args {
    /// Input WAV file
    input: String,
    /// Output WAV file (16-bit)
    output: String,
    /// gentle | normal | max
    #[arg(short, long, default_value = "normal")]
    strength: Strength,
    /// Keep sudden sounds (clangs, pops, clicks)
    #[arg(long)]
    no_transients: bool,
    /// Don't notch 50/60 Hz hum
    #[arg(long)]
    no_hum: bool,
    /// Don't high-pass at 80 Hz
    #[arg(long)]
    no_highpass: bool,
    /// Don't gate between words
    #[arg(long)]
    no_gate: bool,
    /// Don't boost voice harmonics
    #[arg(long)]
    no_boost: bool,
    /// Skip voice enhancement (de-muffle EQ, dereverb, AGC, limiter)
    #[arg(long)]
    no_enhance: bool,
    /// De-muffle / dereverb strength, 0.0-1.0
    #[arg(long, default_value_t = 0.6)]
    demuffle: f32,
    /// Use the Wiener gain instead of MMSE-LSA
    #[arg(long)]
    wiener: bool,
    /// Optional: learn "lock to my voice" from this WAV (3-5 s of the main speaker alone).
    /// Off by default: all voices are kept.
    #[arg(long, value_name = "WAV")]
    voice: Option<String>,
    /// Load a saved voice profile
    #[arg(long, value_name = "FILE")]
    profile: Option<String>,
    /// Save the learned voice profile here
    #[arg(long, value_name = "FILE")]
    save_profile: Option<String>,
    /// Use the real-time (causal, low-latency) engine instead of the offline one
    #[arg(long)]
    stream: bool,
    /// Look-ahead for --stream, in ms
    #[arg(long, default_value_t = 24.0)]
    lookahead_ms: f32,
    /// Mix all channels to mono before cleaning
    #[arg(long)]
    mono: bool,
}

fn run(a: Args) -> Result<(), String> {
    let mut opts = Options {
        strength: a.strength,
        transients: !a.no_transients,
        hum_removal: !a.no_hum,
        highpass: !a.no_highpass,
        voice_gate: !a.no_gate,
        harmonic_boost: !a.no_boost,
        estimator: if a.wiener { Estimator::Wiener } else { Estimator::LogMmse },
        lookahead_ms: a.lookahead_ms,
        enhance: !a.no_enhance,
        demuffle_strength: a.demuffle.clamp(0.0, 1.0),
        ..Options::default()
    };
    if let Some(p) = &a.profile {
        let t = std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?;
        opts.voice_profile = Some(VoiceProfile::from_text(&t).map_err(|e| e.to_string())?);
    }
    if let Some(v) = &a.voice {
        let (ch, sr) = read_wav(v).map_err(|e| format!("{v}: {e}"))?;
        let mono = mixdown(&ch);
        let prof = VoiceProfile::learn(&mono, sr).map_err(|e| e.to_string())?;
        eprintln!("voice profile: F0 {:.0}-{:.0} Hz (median {:.0} Hz)", prof.f0_low, prof.f0_high, prof.f0_median);
        opts.voice_profile = Some(prof);
    }
    if let (Some(path), Some(p)) = (&a.save_profile, &opts.voice_profile) {
        std::fs::write(path, p.to_text()).map_err(|e| format!("{path}: {e}"))?;
        eprintln!("saved profile to {path}");
    }
    let (mut chans, sr) = read_wav(&a.input).map_err(|e| format!("{}: {e}", a.input))?;
    if a.mono && chans.len() > 1 {
        chans = vec![mixdown(&chans)];
    }
    let t0 = std::time::Instant::now();
    let out: Vec<Vec<f32>> = chans
        .iter()
        .map(|c| {
            if a.stream {
                let mut cl = Cleaner::new(sr, opts.clone());
                let lat = cl.latency_samples();
                let mut y = Vec::with_capacity(c.len() + lat);
                for chunk in c.chunks(512) {
                    y.extend(cl.process(chunk));
                }
                y.extend(cl.flush());
                y.drain(..lat);
                y.truncate(c.len());
                y
            } else {
                voiceclean::clean(c, sr, &opts)
            }
        })
        .collect();
    write_wav(&a.output, &out, sr).map_err(|e| format!("{}: {e}", a.output))?;
    let secs = chans.first().map_or(0, |c| c.len()) as f32 / sr as f32;
    eprintln!("cleaned {:.1} s of audio in {:.2} s -> {}", secs, t0.elapsed().as_secs_f32(), a.output);
    Ok(())
}

fn mixdown(ch: &[Vec<f32>]) -> Vec<f32> {
    let n = ch.iter().map(|c| c.len()).min().unwrap_or(0);
    (0..n).map(|i| ch.iter().map(|c| c[i]).sum::<f32>() / ch.len() as f32).collect()
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

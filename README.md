# voiceclean

Voice cleanup with **classical DSP only**: no neural networks, no trained weights, no network calls, no ML of any kind. It removes fans, heaters, hiss and mains hum, knocks down sudden sounds (pans clanging, popcorn, cups dropping, clicks, footsteps), and then makes voices clearer by de-muffling the tone, trimming room echo and evening out the level. **Every voice is kept and enhanced**; "lock to my voice" is optional and off by default.

You can use it as:

- a **Rust crate**, pulled straight from GitHub
- a **CLI**: `voiceclean in.wav out.wav --strength max`
- a **C / C++ library** through a C ABI (`include/voiceclean.h`, a cdylib)
- **WebAssembly**: prebuilt in `pkg/`, so you can import it from a CDN with nothing installed

> Replace `olivercraftboycompany-design` below (and in `Cargo.toml`) with your GitHub user once the repo is pushed.

## Use it from the browser (no install)

```html
<script type="module">
  import init, { clean } from "https://cdn.jsdelivr.net/gh/olivercraftboycompany-design/voiceclean@v0.1.0/pkg/voiceclean.js";
  await init();
  const buf = await new AudioContext().decodeAudioData(await (await fetch("noisy.wav")).arrayBuffer());
  const cleaned = clean(buf.getChannelData(0), buf.sampleRate, "normal", true); // Float32Array
</script>
```

`clean(samples, sampleRate, strength?, transients?, enhance?, demuffle?)`: `strength` is `"gentle" | "normal" | "max"`, `enhance` defaults to `true`, and `demuffle` goes from `0` to `1`. Also exported: `Cleaner` (streaming: `new Cleaner(sr)`, `.process(chunk)`, `.latency`, `.setBypass()`, `.setEnhance()`, `.setDemuffleStrength()`, `.setVoiceProfile()`), `VoiceProfile.learn(samples, sr)` / `.toText()` / `VoiceProfile.fromText()`, and `cleanWithProfile(...)`. TypeScript types are in `pkg/voiceclean.d.ts`.

Tip: pin a tag (`@v0.1.0`) rather than `@main`. jsDelivr caches branches for up to 12 hours. jsDelivr serves the `.wasm` from the same folder, and `init()` finds it automatically.

## Rust

```toml
[dependencies]
voiceclean = { git = "https://github.com/olivercraftboycompany-design/voiceclean", default-features = false }
# default-features = false skips the CLI deps; add features = ["wav"] for clean_file()
```

```rust
use voiceclean::{clean, Cleaner, Options, Strength, VoiceProfile};

// Offline (best quality: look-ahead and zero-phase filters)
let out: Vec<f32> = clean(&samples, 48_000, &Options::with_strength(Strength::Normal));

// Denoise only (keeps the recording's own level and tone)
let out = clean(&samples, 48_000, &Options::denoise_only());

// Real time: any chunk size in, same size out, fixed latency
let mut c = Cleaner::new(48_000, Options::default());
let y = c.process(&chunk);            // or c.process_into(&chunk, &mut out)
println!("latency: {} samples", c.latency_samples());
c.set_bypass(true);                   // A/B against the untouched input

// Optional: lock to one speaker (3–5 s of them talking alone)
let me = VoiceProfile::learn(&calibration, 48_000)?;
let opts = Options { voice_profile: Some(me), ..Options::default() };
```

With the `wav` feature: `voiceclean::clean_file("in.wav", "out.wav", &opts)`. Multi-channel files are cleaned one channel at a time.

### Options

| Field | Default | What it does |
|---|---|---|
| `strength` | `Normal` | `Gentle` (~12 dB max reduction), `Normal` (~18 dB), `Max` (~26 dB, harder gating) |
| `transients` | `true` | Suppress clangs, pops, clicks and thuds |
| `hum_removal` | `true` | Auto-detect 50/60 Hz hum and notch it and its harmonics |
| `highpass` | `true` | 80 Hz high-pass plus a gentle low-pass |
| `noise_reduction` | `true` | Steady-noise reduction (MCRA + MMSE-LSA) |
| `harmonic_boost` | `true` | Lift the harmonics of **any** voice, trim noise between them |
| `voice_gate` | `true` | Extra attenuation between words |
| `enhance` | `true` | De-muffle EQ, late-reverb suppression, speech AGC/compressor, limiter |
| `demuffle_strength` | `0.6` | 0–1: how hard the EQ and dereverb work (0 = only AGC + limiter) |
| `estimator` | `LogMmse` | Or `Wiener` |
| `voice_profile` | `None` | Optional voice lock (off = keep everyone) |
| `lookahead_ms` | `24` | Streaming look-ahead (latency ≈ 32 ms + this). Offline always uses ≥ 96 ms |

## CLI

```sh
cargo install --git https://github.com/olivercraftboycompany-design/voiceclean
voiceclean in.wav out.wav                          # normal strength, enhancement on
voiceclean in.wav out.wav --strength max --demuffle 0.9
voiceclean in.wav out.wav --no-enhance             # denoise only
voiceclean in.wav out.wav --voice me.wav --save-profile me.profile   # optional voice lock
voiceclean in.wav out.wav --profile me.profile
voiceclean in.wav out.wav --stream                 # use the real-time engine
```

Flags: `--no-transients --no-hum --no-highpass --no-gate --no-boost --no-enhance --wiener --mono --lookahead-ms N`. Input is WAV only (8/16/24/32-bit PCM or float); output is 16-bit WAV. For other formats, convert first, e.g. `ffmpeg -i in.m4a in.wav`.

## C / C++

```sh
cargo build --release      # target/release/libvoiceclean.{so,dylib,a} / voiceclean.dll
cc examples/c/demo.c -Iinclude -Ltarget/release -lvoiceclean -lm -o demo
```

```c
#include "voiceclean.h"
VcOptions o; vc_options_default(&o);          /* always start from defaults */
vc_clean(in, n, 48000, &o, NULL, out);        /* offline */
VcCleaner *c = vc_cleaner_new(48000, &o, NULL);
vc_cleaner_process(c, chunk_in, chunk_out, 480); /* streaming */
vc_cleaner_free(c);
```

Rust panics never cross the boundary (they become `VC_ERR_PANIC`), and NULL handles are safe.

## How it works

All of it is textbook signal processing:

1. **Front end.** An 80 Hz Butterworth high-pass and a gentle low-pass (zero-phase offline, causal when streaming). The **hum detector** compares Goertzel power at 50/60 Hz harmonics with their ±7 Hz neighbours over 0.5 s blocks, then notches every harmonic it finds (~3 Hz wide).
2. **STFT.** Hann window, ~32 ms, 75% overlap, weighted overlap-add (reconstruction error < 1e-7 with processing off).
3. **Noise tracking.** MCRA (Cohen & Berdugo 2001), which adapts to fans and heaters in 1–2 s. Offline runs start from the quietest 15% of frames.
4. **Gain.** Decision-directed a-priori SNR + Ephraim–Malah MMSE log-spectral amplitude (or Wiener), with a spectral floor. Noise-only frames get time smoothing and a 3-bin frequency median to stop "musical noise".
5. **Transients.** Onset detection from per-bin jumps against a running background, spectral flatness, low-band rise and YIN harmonicity. An impact's bins are clamped to the spectrum just before it, with 2 frames of pre-roll from the look-ahead. **Plosive protection:** an onset that follows a near-silent closure, isn't louder than the speech, and is followed by voice-like voicing is left alone.
6. **Pitch.** YIN's cumulative-mean-normalised difference, computed from a noise-subtracted power spectrum (Wiener–Khinchin), F0 75–450 Hz, with an octave-jump guard. "Voice-like" frames (voiced, plausible pitch, real energy at the low harmonics) can come from **any speaker**. Their harmonics are lifted and noisy bins between harmonics are trimmed.
7. **Voice lock (optional).** Learns an F0 range and a 16-band spectral envelope from a calibration clip. Voiced frames outside it get their harmonics attenuated, and the frame is turned down and treated as non-speech by the gate.
8. **VAD gate.** Energy SNR + harmonicity + high-band SNR, with look-ahead pre-roll, 200 ms hold and 80 ms release.
9. **Enhancement** (`enhance`):
   - **Adaptive de-muffle EQ.** Measures the long-term speech spectrum in 1/3-octave bands (speech frames only) and pulls it toward a clear-speech target: flat to 500 Hz, −4.5 dB/oct above, +2.5 dB presence near 3 kHz. That restores 2–6 kHz presence and trims 200–500 Hz boxiness. Boost is capped at +10 dB × strength, scaled per bin by the noise reducer's confidence so noise isn't amplified, and faded out between words.
   - **Late-reverb suppression** (Lebart 2001). Predicts the late reverberant spectrum from 50 ms earlier using a T60 estimated online from decay slopes after speech offsets. Mild floor (−8 dB at strength 1).
   - **Speech AGC** to −20 dBFS active-speech RMS (±12 dB, updates only during speech), a 3:1 compressor above −14 dBFS, and a −1 dBFS peak limiter.

## Test results

`cargo test --release` runs 24 tests on deterministic synthetic signals. Full table: [TEST_RESULTS.md](TEST_RESULTS.md). Highlights (denoise-only SNR improvement):

| Scenario | Δ SNR | Δ segSNR |
|---|---|---|
| Fan/heater noise at 5 dB SNR (16 kHz / 48 kHz) | +11.4 / +9.6 dB | +8.3 / +7.1 dB |
| Fan noise at 0 dB | +12.4 dB | +8.8 dB |
| Same, real-time streaming engine | +9.2 dB | +7.1 dB |
| Two different talkers + fan (both kept) | +9.8 dB | +8.7 dB |
| 60 Hz hum + 5 harmonics at 0 dB | +18.9 dB | +23.1 dB |
| Clicks, clangs, pops, thuds at 0 dB (16 / 48 kHz) | +4.5 / +2.1 dB | +3.1 / +2.5 dB |
| Second talker at +3 dB, with voice lock | +3.4 dB | −0.1 dB |
| Clean speech (35 dB SNR): damage check | −0.0 dB | −0.5 dB |

Enhancer: a muffled recording (1.2 kHz low-pass) gets **+6.6 dB** more 2–5 kHz share with no clipping. AGC moves quiet (−48 dBFS) and loud (−18 dBFS) speech toward −20 dBFS. The speech-to-pause ratio doesn't get worse. Speech-to-reverb-tail ratio improves 0.6 dB.

```sh
cargo test --release -- --nocapture --test-threads=1   # prints the RESULT| lines
node tests/wasm_smoke.mjs                               # tests the committed pkg/
```

## Honest limits

- **Overlapping talkers can't be truly separated without AI.** Voice lock works mostly by pitch: it helps when the other person's pitch is clearly different (+3.4 dB in the test), does little when the pitches are similar, and only partly attenuates someone talking at the same time as you. Without a profile, every voice is kept on purpose.
- **Impacts under speech are harder than impacts in pauses.** A pan ringing while someone talks is only partly removed (about 2–6 dB). Speech harmonics are protected first, and a clang at the same pitch as the voice can slip through. Impacts in pauses drop 7–20 dB.
- **Plosive protection is a heuristic.** A bang right before someone starts talking can be mistaken for a "p" and kept. A hard "t" that is louder than the talker's vowels can be trimmed.
- **Steady tones at multiples of 50/60 Hz are treated as hum**, including a perfectly steady sung note at 120 Hz. Real speech pitch moves, so this rarely matters.
- **Steady noise that never pauses**, or a recording with no pauses at all, gives the offline noise estimate less to work with, and MCRA needs 1–2 s to adapt to a new noise.
- **The enhancer changes level and tone on purpose.** Turn it off (`enhance: false`, `--no-enhance`) if you need the original loudness or timbre. Dereverb is deliberately mild: heavy echo stays audible. The AGC is slow (1–2 s), and the limiter has no look-ahead (the soft clip catches the rest).
- **Streaming latency** is about 56 ms by default (32 ms window + 24 ms look-ahead). `lookahead_ms: 0` gives ~32 ms with weaker plosive protection.
- All tests use **synthetic** speech and noise. Real recordings will vary; tune `strength` and `demuffle_strength` by ear.
- Mono in, mono out per channel. Stereo channels are processed independently.

## Building

```sh
cargo build --release                     # lib + CLI + cdylib
cargo test --release
# WebAssembly (needs wasm-pack + the wasm32-unknown-unknown target):
wasm-pack build --target web --release --out-dir pkg -- --no-default-features
rm pkg/.gitignore                         # pkg/ is committed so the CDN can serve it
```

Dependencies are pure Rust and non-ML: `rustfft`, plus `hound` (WAV) and `clap` (CLI) behind features, and `wasm-bindgen` for the wasm32 target only.

## License

MIT. See [LICENSE](LICENSE).

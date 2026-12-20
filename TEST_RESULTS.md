# Test results

Produced by `cargo test --release -- --nocapture --test-threads=1` (Rust 1.100.1, aarch64 Linux).
All signals are synthetic and deterministic (see `tests/common/mod.rs`): a speech-like voice (harmonics with gliding F0 100–150 Hz, vowel formants, syllables and pauses, fricatives and plosive bursts) mixed with each noise.

Waveform SNR is measured against the clean voice passed through the same fixed 80 Hz high-pass/low-pass, so removing rumble below 80 Hz isn't punished. These rows use `Options::denoise_only()` (enhancement off): the enhancer changes level and tone on purpose, so plain SNR would count that as error. The enhancer has its own measurements below.

| Scenario | Rate | Input SNR | Output SNR | Δ SNR | Input segSNR | Output segSNR | Δ segSNR | Quieter in pauses |
|---|---|---|---|---|---|---|---|---|
| fan (5 dB) | 16 kHz | 5.00 dB | 16.37 dB | **+11.37** | 6.21 dB | 14.55 dB | +8.34 | 22.2 dB |
| fan (5 dB) | 48 kHz | 5.00 dB | 14.62 dB | **+9.62** | 5.98 dB | 13.05 dB | +7.08 | 20.6 dB |
| fan (0 dB) | 16 kHz | 0.00 dB | 12.36 dB | **+12.36** | 1.85 dB | 10.61 dB | +8.76 | 24.1 dB |
| fan (5 dB) streaming | 16 kHz | 5.00 dB | 14.23 dB | **+9.23** | 6.21 dB | 13.29 dB | +7.08 | 12.9 dB |
| two voices + fan (5 dB), both kept | 16 kHz | 5.00 dB | 14.82 dB | **+9.82** | 5.38 dB | 14.04 dB | +8.66 | 23.9 dB |
| hum 60 Hz (0 dB) | 16 kHz | 0.00 dB | 18.93 dB | **+18.93** | 0.87 dB | 23.92 dB | +23.05 | 22.1 dB |
| hum 60 Hz (0 dB), hum notch off | 16 kHz | 0.00 dB | 12.77 dB | **+12.77** | 0.87 dB | 11.75 dB | +10.88 | 22.5 dB |
| impacts (0 dB) transients ON | 16 kHz | -0.00 dB | 4.49 dB | **+4.49** | 17.54 dB | 20.60 dB | +3.06 | 13.9 dB |
| impacts (0 dB) transients OFF | 16 kHz | -0.00 dB | 0.81 dB | **+0.81** | 17.54 dB | 19.98 dB | +2.45 | 0.3 dB |
| impacts (0 dB) transients ON | 48 kHz | -0.00 dB | 2.09 dB | **+2.09** | 12.99 dB | 15.48 dB | +2.50 | 4.7 dB |
| impacts (0 dB) transients OFF | 48 kHz | -0.00 dB | 0.73 dB | **+0.73** | 12.99 dB | 15.43 dB | +2.44 | 0.2 dB |
| clean speech (35 dB) | 16 kHz | 35.00 dB | 34.99 dB | **-0.01** | 32.39 dB | 31.89 dB | -0.50 | 13.9 dB |
| clean speech (35 dB), gentle | 16 kHz | 35.00 dB | 35.80 dB | **+0.80** | 32.39 dB | 32.08 dB | -0.32 | 12.4 dB |
| 2nd voice (+3 dB), no profile | 16 kHz | 3.00 dB | 3.05 dB | **+0.05** | 18.44 dB | 17.97 dB | -0.47 | 0.2 dB |
| 2nd voice (+3 dB), voice lock | 16 kHz | 3.00 dB | 6.41 dB | **+3.41** | 18.44 dB | 18.34 dB | -0.10 | 7.1 dB |
| 2nd voice (+3 dB), voice lock, max | 16 kHz | 3.00 dB | 6.47 dB | **+3.47** | 18.44 dB | 18.37 dB | -0.07 | 7.5 dB |
| fan (5 dB) gentle | 16 kHz | 5.00 dB | 15.80 dB | **+10.80** | 6.04 dB | 13.94 dB | +7.91 | 18.2 dB |
| fan (5 dB) normal | 16 kHz | 5.00 dB | 15.90 dB | **+10.90** | 6.04 dB | 14.15 dB | +8.12 | 21.9 dB |
| fan (5 dB) max | 16 kHz | 5.00 dB | 15.87 dB | **+10.87** | 6.04 dB | 14.24 dB | +8.21 | 23.9 dB |
| fan (5 dB) wiener | 16 kHz | 5.00 dB | 15.93 dB | **+10.93** | 6.04 dB | 14.21 dB | +8.17 | 25.4 dB |

## Other measurements

**De-muffle (4th-order low-pass at 1.2 kHz + noise, default options)**

- 2-5 kHz share: input -37.90 dB, denoise-only -39.63 dB, enhanced -31.25 dB (+6.6 dB), peak 0.615

**Speech AGC (target −20 dBFS active-speech RMS)**

- quiet: active speech -47.7 dBFS -> -37.9 dBFS, output peak 0.109
- loud: active speech -17.7 dBFS -> -21.3 dBFS, output peak 0.818

**Enhancer vs noise between words (fan at 10 dB)**

- speech-to-pause ratio: denoise-only 33.4 dB, enhanced 34.6 dB  ·  SI-SNR in 10.41 -> enhanced 13.38 dB

**Late-reverb suppression (synthetic room, T60 0.6 s, gate off, demuffle 1.0)**

- speech-to-tail ratio: input 8.5 dB, denoise-only 8.6 dB, enhanced 9.2 dB (est. T60 0.71 s, true 0.60 s)

**All voices kept (two talkers, no profile)**

- second voice correlation with output 0.820

**Voice-lock profile learned from 4 s calibration**

- F0 89.8-169.7 Hz, median 134.6

**Hum detection**

- 16000 · base 60 Hz · notches [60.0, 120.0, 180.0, 240.0, 300.0, 360.0]
- 48000 · base 50 Hz · notches [50.0, 100.0, 150.0, 200.0, 250.0, 300.0]

**STFT perfect reconstruction (everything off)**

- 8000 · latency 447 samples (55.9 ms) · max err 5.96e-8
- 16000 · latency 895 samples (55.9 ms) · max err 5.96e-8
- 44100 · latency 2463 samples (55.9 ms) · max err 8.94e-8
- 48000 · latency 2687 samples (56.0 ms) · max err 8.94e-8

## Tests run

- `gain::tests::e1_values`
- `gain::tests::lsa_limits`
- `a_fan_noise`
- `a_fan_noise_streaming`
- `all_voices_are_kept_by_default`
- `b_hum_60hz`
- `bypass_outputs_delayed_input`
- `c_abi_roundtrip`
- `c_impacts`
- `clean_speech_is_preserved`
- `d_second_voice`
- `enhance_agc_levels_quiet_and_loud_speech`
- `enhance_demuffles_lowpassed_speech`
- `enhance_does_not_boost_noise_between_words`
- `enhance_reduces_late_reverb`
- `hum_detector_finds_50_and_60`
- `offline_passthrough_is_identity`
- `profile_learning_and_roundtrip`
- `silence_and_garbage_input_are_safe`
- `stft_perfect_reconstruction_streaming`
- `streaming_is_chunk_size_invariant`
- `strength_orders_noise_reduction`

Summary: ok. 2 passed; 0 failed; ok. 0 passed; 0 failed; ok. 20 passed; 0 failed; ok. 2 passed; 0 failed

Also checked by hand (not in `cargo test`):

- `node tests/wasm_smoke.mjs` against the committed `pkg/`: offline SNR 8.84 → 14.64 dB (enhance off), streaming and profile OK, enhanced output finite and within ±1.
- `examples/c/demo.c` built with `gcc -Wall -Wextra` (no warnings) and linked to `libvoiceclean.so`: SNR 8.82 → 14.66 dB, streaming latency 895 samples at 16 kHz.
- CLI on 10 s of 48 kHz audio: about 0.22 s per run (~45× real time) on a 2-core ARM sandbox.

/*
 * voiceclean — classical-DSP voice cleanup (no AI/ML). C API.
 *
 * Build the shared/static library with:   cargo build --release
 *   Linux:   target/release/libvoiceclean.so   (and .a / .rlib)
 *   macOS:   target/release/libvoiceclean.dylib
 *   Windows: target/release/voiceclean.dll (+ .dll.lib)
 *
 * All audio is mono float32 in [-1, 1]. Every function is safe to call with
 * NULL handles (it just returns an error / does nothing). Rust panics never
 * cross this boundary.
 *
 * MIT License.
 */
#ifndef VOICECLEAN_H
#define VOICECLEAN_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define VC_OK 0
#define VC_ERR_ARG (-1)    /* NULL pointer where data was expected */
#define VC_ERR_RATE (-2)   /* sample rate outside 8000..192000 */
#define VC_ERR_PANIC (-3)  /* internal error */

#define VC_STRENGTH_GENTLE 0
#define VC_STRENGTH_NORMAL 1
#define VC_STRENGTH_MAX 2

typedef struct VcOptions {
    int strength;         /* VC_STRENGTH_* */
    int transients;       /* 1 = suppress clangs, pops, clicks, thuds */
    int hum_removal;      /* 1 = auto-detect and notch 50/60 Hz hum */
    int highpass;         /* 1 = 80 Hz high-pass + gentle low-pass */
    int noise_reduction;  /* 1 = stationary noise reduction (fans, hiss) */
    int harmonic_boost;   /* 1 = favour the voice's harmonics */
    int voice_gate;       /* 1 = extra attenuation between words */
    int estimator;        /* 0 = MMSE log-spectral amplitude, 1 = Wiener */
    float lookahead_ms;   /* streaming look-ahead (default 24) */
    int enhance;          /* 1 = de-muffle EQ, dereverb, speech AGC, limiter */
    float demuffle_strength; /* 0.0 .. 1.0 (default 0.6) */
} VcOptions;

typedef struct VcCleaner VcCleaner;  /* opaque streaming cleaner */
typedef struct VcProfile VcProfile;  /* opaque "lock to my voice" profile */

/* Fill *out with the defaults (normal strength, everything on, voice lock off).
 * Always call this first so new fields get sane values. */
void vc_options_default(VcOptions *out);

/* Library version, e.g. "0.1.0". Static string, do not free. */
const char *vc_version(void);

/* Offline clean (best quality, non-causal). output must hold len floats and
 * may alias input. opts / profile may be NULL. */
int vc_clean(const float *input, size_t len, uint32_t sample_rate,
             const VcOptions *opts, const VcProfile *profile, float *output);

/* Streaming (real-time) cleaner. Returns NULL for an unsupported rate. */
VcCleaner *vc_cleaner_new(uint32_t sample_rate, const VcOptions *opts, const VcProfile *profile);
/* Process any number of samples; always writes exactly len samples. */
int vc_cleaner_process(VcCleaner *c, const float *input, float *output, size_t len);
/* Fixed delay between input and output, in samples. */
size_t vc_cleaner_latency(const VcCleaner *c);
/* 1 = A/B bypass (untouched input, same latency). */
void vc_cleaner_set_bypass(VcCleaner *c, int on);
void vc_cleaner_free(VcCleaner *c);

/* Learn a profile from 3-5 s of the main speaker talking alone.
 * Returns NULL if there was not enough clear voice. */
VcProfile *vc_profile_learn(const float *input, size_t len, uint32_t sample_rate);
void vc_profile_free(VcProfile *p);

#ifdef __cplusplus
}
#endif

#endif /* VOICECLEAN_H */

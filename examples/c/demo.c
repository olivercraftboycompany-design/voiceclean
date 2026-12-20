/* Minimal C example: clean a synthetic noisy tone offline and in streaming mode.
 *
 *   cargo build --release
 *   cc examples/c/demo.c -Iinclude -Ltarget/release -lvoiceclean -lm -o vc_demo
 *   LD_LIBRARY_PATH=target/release ./vc_demo        (macOS: DYLD_LIBRARY_PATH)
 */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include "voiceclean.h"

int main(void) {
    const uint32_t sr = 16000;
    const size_t n = sr * 3;
    float *x = malloc(n * sizeof *x), *y = malloc(n * sizeof *y), *ref = malloc(n * sizeof *ref);
    unsigned seed = 1;
    double phase = 0.0;
    for (size_t i = 0; i < n; i++) {
        double t = (double)i / sr;
        double f0 = 125 + 20 * sin(2 * M_PI * 0.7 * t);
        phase += 2 * M_PI * f0 / sr;
        double env = sin(2 * M_PI * 1.5 * t);
        env = env > 0 ? sqrt(env) : 0;
        double s = 0;
        for (int h = 1; h < 25; h++) s += sin(h * phase) / h;
        ref[i] = (float)(0.15 * env * s);
        seed = seed * 1103515245u + 12345u;
        x[i] = ref[i] + 0.05f * ((float)seed / 4294967296.0f * 2.0f - 1.0f);
    }

    VcOptions o;
    vc_options_default(&o);
    o.strength = VC_STRENGTH_NORMAL;
    o.enhance = 0; /* measure the denoiser; enhancement changes level/tone on purpose */
    if (vc_clean(x, n, sr, &o, NULL, y) != VC_OK) { fprintf(stderr, "vc_clean failed\n"); return 1; }

    double se = 0, ein = 0, eout = 0;
    for (size_t i = 0; i < n; i++) {
        se += ref[i] * ref[i];
        ein += (x[i] - ref[i]) * (x[i] - ref[i]);
        eout += (y[i] - ref[i]) * (y[i] - ref[i]);
    }
    printf("voiceclean %s (C ABI): SNR %.2f dB -> %.2f dB\n", vc_version(), 10 * log10(se / ein), 10 * log10(se / eout));

    o.enhance = 1;              /* default: de-muffle EQ, dereverb, AGC, limiter */
    o.demuffle_strength = 0.6f;
    VcCleaner *c = vc_cleaner_new(sr, &o, NULL);
    if (!c) { fprintf(stderr, "vc_cleaner_new failed\n"); return 1; }
    for (size_t i = 0; i < n; i += 160) {
        size_t m = n - i < 160 ? n - i : 160;
        vc_cleaner_process(c, x + i, y + i, m);
    }
    printf("streaming latency: %zu samples (%.1f ms)\n", vc_cleaner_latency(c), 1000.0 * vc_cleaner_latency(c) / sr);
    vc_cleaner_free(c);

    VcProfile *p = vc_profile_learn(ref, n, sr);
    printf("profile learned: %s\n", p ? "yes" : "no");
    vc_profile_free(p);
    free(x); free(y); free(ref);
    return 0;
}

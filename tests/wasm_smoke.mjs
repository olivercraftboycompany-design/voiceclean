// Smoke test for the prebuilt WebAssembly package in pkg/.
// Run: node tests/wasm_smoke.mjs   (Node 18+)
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import init, { initSync, clean, Cleaner, VoiceProfile, version } from "../pkg/voiceclean.js";

const wasmPath = fileURLToPath(new URL("../pkg/voiceclean_bg.wasm", import.meta.url));
initSync({ module: readFileSync(wasmPath) });

const sr = 16000, n = sr * 3;
let seed = 1;
const rnd = () => ((seed = (seed * 1103515245 + 12345) >>> 0) / 4294967296) * 2 - 1;
const speech = new Float32Array(n), noisy = new Float32Array(n);
// speech-like: F0 gliding 105-145 Hz with vibrato, smooth syllables with pauses
let phase = 0;
for (let i = 0; i < n; i++) {
  const t = i / sr;
  const f0 = 125 + 20 * Math.sin(2 * Math.PI * 0.7 * t) + 2 * Math.sin(2 * Math.PI * 5 * t);
  phase += 2 * Math.PI * f0 / sr;
  const env = Math.max(0, Math.sin(2 * Math.PI * 1.5 * t)) ** 0.5;
  let s = 0;
  for (let h = 1; h < 25; h++) s += Math.sin(h * phase) / h;
  speech[i] = 0.15 * env * s;
  noisy[i] = speech[i] + 0.05 * rnd();
}
const snr = (ref, y) => { let a = 0, b = 0; for (let i = 0; i < ref.length; i++) { a += ref[i] ** 2; b += (ref[i] - y[i]) ** 2; } return 10 * Math.log10(a / b); };

// enhance=false so the waveform SNR measures the denoiser (enhancement changes level/tone)
const out = clean(noisy, sr, "normal", true, false);
const enh = clean(noisy, sr, "normal", true, true, 0.6);
if (!enh.every(Number.isFinite) || enh.some((v) => Math.abs(v) > 1)) throw new Error("enhanced output not sane");
if (!(out instanceof Float32Array) || out.length !== n) throw new Error("bad output");
if (!out.every(Number.isFinite)) throw new Error("NaN in output");
if (!(snr(speech, out) > snr(speech, noisy) + 3)) throw new Error("wasm clean did not improve SNR");
console.log(`voiceclean ${version()} wasm: offline SNR ${snr(speech, noisy).toFixed(2)} dB -> ${snr(speech, out).toFixed(2)} dB`);

const c = new Cleaner(sr, "normal", true);
c.setEnhance(true);
c.setDemuffleStrength(0.8);
const lat = c.latency;
const stream = new Float32Array(n);
for (let i = 0; i < n; i += 128) stream.set(c.process(noisy.subarray(i, i + 128)), i);
console.log(`wasm streaming: latency ${lat} samples, finite=${stream.every(Number.isFinite)}`);

const prof = VoiceProfile.learn(speech, sr);
console.log(`wasm profile: F0 ${prof.f0Low.toFixed(1)}-${prof.f0High.toFixed(1)} Hz`);
const p2 = VoiceProfile.fromText(prof.toText());
if (Math.abs(p2.f0Low - prof.f0Low) > 0.01) throw new Error("profile roundtrip");
try { clean(noisy, 1000); throw new Error("should reject 1 kHz"); } catch (e) { if (!String(e).includes("unsupported")) throw e; }
console.log("WASM_SMOKE_OK");

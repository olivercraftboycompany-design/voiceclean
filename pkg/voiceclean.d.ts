/* tslint:disable */
/* eslint-disable */

/**
 * Streaming cleaner for real-time use (e.g. inside an AudioWorklet).
 */
export class Cleaner {
    free(): void;
    [Symbol.dispose](): void;
    constructor(sample_rate: number, strength?: string | null, transients?: boolean | null, lookahead_ms?: number | null);
    /**
     * Process into an existing Float32Array of the same length.
     */
    processInto(input: Float32Array | number[], output: Float32Array): void;
    /**
     * Process a chunk; returns the same number of samples.
     */
    process(input: Float32Array | number[]): Float32Array;
    setBypass(on: boolean): void;
    setDemuffleStrength(s: number): void;
    setEnhance(on: boolean): void;
    setStrength(strength: string): void;
    setTransients(on: boolean): void;
    setVoiceProfile(profile?: VoiceProfile | null): void;
    /**
     * Delay in samples.
     */
    readonly latency: number;
}

/**
 * "Lock to my voice" profile.
 */
export class VoiceProfile {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    static fromText(text: string): VoiceProfile;
    /**
     * Learn from 3–5 s of the main speaker talking alone.
     */
    static learn(samples: Float32Array | number[], sample_rate: number): VoiceProfile;
    toText(): string;
    readonly f0High: number;
    readonly f0Low: number;
}

/**
 * Clean a mono Float32Array offline. `strength`: "gentle" | "normal" | "max".
 * `enhance` (default true): de-muffle EQ, dereverb, AGC. `demuffle`: 0..1 (default 0.6).
 */
export function clean(samples: Float32Array | number[], sample_rate: number, strength?: string | null, transients?: boolean | null, enhance?: boolean | null, demuffle?: number | null): Float32Array;

/**
 * Same as `clean`, locked to a learned voice profile.
 */
export function cleanWithProfile(samples: Float32Array | number[], sample_rate: number, profile: VoiceProfile, strength?: string | null, transients?: boolean | null): Float32Array;

/**
 * Library version.
 */
export function version(): string;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_cleaner_free: (a: number, b: number) => void;
    readonly __wbg_voiceprofile_free: (a: number, b: number) => void;
    readonly clean: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number, number];
    readonly cleanWithProfile: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number, number];
    readonly cleaner_latency: (a: number) => number;
    readonly cleaner_new: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly cleaner_process: (a: number, b: number, c: number) => [number, number];
    readonly cleaner_processInto: (a: number, b: number, c: number, d: number, e: number, f: any) => void;
    readonly cleaner_setBypass: (a: number, b: number) => void;
    readonly cleaner_setDemuffleStrength: (a: number, b: number) => void;
    readonly cleaner_setEnhance: (a: number, b: number) => void;
    readonly cleaner_setStrength: (a: number, b: number, c: number) => [number, number];
    readonly cleaner_setTransients: (a: number, b: number) => void;
    readonly cleaner_setVoiceProfile: (a: number, b: number) => void;
    readonly version: () => [number, number];
    readonly voiceprofile_f0High: (a: number) => number;
    readonly voiceprofile_f0Low: (a: number) => number;
    readonly voiceprofile_fromText: (a: number, b: number) => [number, number, number];
    readonly voiceprofile_learn: (a: number, b: number, c: number) => [number, number, number];
    readonly voiceprofile_toText: (a: number) => [number, number];
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;

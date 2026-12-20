/* tslint:disable */
/* eslint-disable */
export const memory: WebAssembly.Memory;
export const __wbg_cleaner_free: (a: number, b: number) => void;
export const __wbg_voiceprofile_free: (a: number, b: number) => void;
export const clean: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number, number];
export const cleanWithProfile: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number, number];
export const cleaner_latency: (a: number) => number;
export const cleaner_new: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
export const cleaner_process: (a: number, b: number, c: number) => [number, number];
export const cleaner_processInto: (a: number, b: number, c: number, d: number, e: number, f: any) => void;
export const cleaner_setBypass: (a: number, b: number) => void;
export const cleaner_setDemuffleStrength: (a: number, b: number) => void;
export const cleaner_setEnhance: (a: number, b: number) => void;
export const cleaner_setStrength: (a: number, b: number, c: number) => [number, number];
export const cleaner_setTransients: (a: number, b: number) => void;
export const cleaner_setVoiceProfile: (a: number, b: number) => void;
export const version: () => [number, number];
export const voiceprofile_f0High: (a: number) => number;
export const voiceprofile_f0Low: (a: number) => number;
export const voiceprofile_fromText: (a: number, b: number) => [number, number, number];
export const voiceprofile_learn: (a: number, b: number, c: number) => [number, number, number];
export const voiceprofile_toText: (a: number) => [number, number];
export const __wbindgen_externrefs: WebAssembly.Table;
export const __wbindgen_malloc: (a: number, b: number) => number;
export const __wbindgen_free: (a: number, b: number, c: number) => void;
export const __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
export const __externref_table_dealloc: (a: number) => void;
export const __wbindgen_start: () => void;

export const wasmModes = ['-simd128', '+simd128'] as const;
export type WasmMode = typeof wasmModes[number];

// Apply the same target features to the benchmark and all its dependencies.
export function wasmEnv(feature: WasmMode) {
    const flags = process.env.CARGO_ENCODED_RUSTFLAGS ??
        (process.env.RUSTFLAGS ?? '').trim().split(/\s+/).join('\x1f');
    return {
        ...process.env,
        CARGO_ENCODED_RUSTFLAGS: [flags, '-C', 'target-feature=' + feature].filter(Boolean).join('\x1f'),
    };
}

mod checker_wasm;

const P: u64 = 0x100000001b3;

#[inline]
fn mix(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(P)
}

#[unsafe(no_mangle)]
pub extern "C" fn tsb_check(num_files: u32, queries_per_file: u32, seed: u32, iters: u32) -> u64 {
    let g = checker_wasm::build_workload(num_files, queries_per_file);
    let mut h = 0u64;
    for i in 0..iters as u64 {
        let st = checker_wasm::check_file_range(&g, 0, g.files.len());
        let call_ck = mix(mix(st.passed, st.failed), st.checksum);
        h = h.wrapping_mul(P) ^ (call_ck ^ (seed as u64) ^ i);
    }
    h
}

#[unsafe(no_mangle)]
pub extern "C" fn tsb_root() -> u32 {
    0x54534232
}

mod checker_wasm;

use std::alloc::{Layout, alloc, dealloc};
use std::slice;

use tsrs_ast::{Kind, SourceFileParseOptions};
use tsrs_core::ScriptKind;
use tsrs_core::arena::Region;
use tsrs_parser::parse_source_file;
use tsrs_scanner::Scanner;

const P: u64 = 0x100000001b3;

#[inline]
fn mix(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(P)
}

#[unsafe(no_mangle)]
pub extern "C" fn bench_alloc(len: usize) -> *mut u8 {
    let layout = Layout::from_size_align(len.max(1), 8).unwrap();
    unsafe { alloc(layout) }
}

#[unsafe(no_mangle)]
pub extern "C" fn bench_free(ptr: *mut u8, len: usize) {
    let layout = Layout::from_size_align(len.max(1), 8).unwrap();
    unsafe { dealloc(ptr, layout) }
}

#[unsafe(no_mangle)]
pub extern "C" fn tsb_scan(ptr: *const u8, len: usize, seed: u32, iters: u32) -> u64 {
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    let text = match core::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => return 0xdead_beef_dead_beef,
    };
    let mut h = 0u64;
    for i in 0..iters as u64 {
        let region = Region::new(65536);
        let _guard = region.enter();
        let leaked = tsrs_core::alloc_str(text);
        let mut scanner = Scanner::new();
        scanner.set_text(leaked);
        let mut cnt = 0u64;
        let mut ck = 0xcbf29ce484222325u64;
        loop {
            let k = scanner.scan();
            if k == Kind::EndOfFile {
                break;
            }
            cnt += 1;
            let v = (k as u16 as u64) | ((scanner.token_start() as u64) << 16);
            ck = mix(ck, v);
        }
        let call_ck = mix(cnt, ck);
        h = h.wrapping_mul(P) ^ (call_ck ^ (seed as u64) ^ i);
    }
    h
}

#[unsafe(no_mangle)]
pub extern "C" fn tsb_parse(ptr: *const u8, len: usize, seed: u32, iters: u32) -> u64 {
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    let text = match core::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => return 0xdead_beef_dead_beef,
    };
    let mut h = 0u64;
    for i in 0..iters as u64 {
        let region = Region::new((len * 4).max(65536));
        let _guard = region.enter();
        let sf = parse_source_file(
            SourceFileParseOptions {
                file_name: "/bench.ts".to_string(),
                ..Default::default()
            },
            text,
            ScriptKind::TS,
        );
        let call_ck = mix(
            mix(sf.statements().nodes().len() as u64, sf.diagnostics().len() as u64),
            sf.identifier_count.get() as u64,
        );
        h = h.wrapping_mul(P) ^ (call_ck ^ (seed as u64) ^ i);
    }
    h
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
    0x54534231
}

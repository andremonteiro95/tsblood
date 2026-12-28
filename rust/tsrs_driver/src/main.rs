mod checker;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;
use tsrs_ast::{Kind, SourceFileParseOptions};
use tsrs_core::ScriptKind;
use tsrs_core::arena::Region;
use tsrs_parser::parse_source_file_embedded;
use tsrs_scanner::Scanner;

fn collect_ts_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("read_dir")
        .map(|e| e.expect("entry").path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect_ts_files(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("ts") {
            out.push(p);
        }
    }
}

fn load_corpus(dir: &str) -> (Vec<String>, Vec<&'static str>, usize) {
    let mut paths = Vec::new();
    collect_ts_files(Path::new(dir), &mut paths);
    let mut pairs: Vec<(String, PathBuf)> = paths
        .into_iter()
        .map(|p| (p.to_string_lossy().into_owned(), p))
        .collect();
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    let mut names = Vec::with_capacity(pairs.len());
    let mut texts = Vec::with_capacity(pairs.len());
    let mut total_bytes = 0usize;
    for (name, p) in pairs {
        let s = fs::read_to_string(&p).expect("read_to_string");
        total_bytes += s.len();
        names.push(name);
        let leaked: &'static str = Box::leak(s.into_boxed_str());
        texts.push(leaked);
    }
    (names, texts, total_bytes)
}

#[inline]
fn mix64(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x100000001b3)
}

fn scan_one(src: &'static str) -> (u64, u64) {
    let mut scanner = Scanner::new();
    scanner.set_text(src);
    let mut count = 0u64;
    let mut h = 0xcbf29ce484222325u64;
    loop {
        let k = scanner.scan();
        if k == Kind::EndOfFile {
            break;
        }
        count += 1;
        let v = (k as u16 as u64) | ((scanner.token_start() as u64) << 16);
        h = mix64(h, v);
    }
    (count, h)
}

fn parse_one(name: &str, src: &'static str) -> (u64, u64, u64) {
    let region = Region::new((src.len() * 4).max(16384));
    let _guard = region.enter();
    let abs_name = if name.starts_with('/') {
        name.to_string()
    } else {
        format!("/{}", name.trim_start_matches("./"))
    };
    let sf = parse_source_file_embedded(
        SourceFileParseOptions {
            file_name: abs_name,
            ..Default::default()
        },
        src,
        ScriptKind::TS,
    );
    let stmts = sf.statements().nodes().len() as u64;
    let diags = sf.diagnostics().len() as u64;
    let idents = sf.identifier_count.get() as u64;
    (stmts, diags, idents)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: tsrs_driver <scan|parse|verify-parse|verify-scan> <dir> [repeats] [threads]");
        std::process::exit(1);
    }
    let mode = args[1].as_str();
    let dir = args[2].as_str();
    let repeats: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
    let threads: usize = args
        .get(4)
        .and_then(|s| s.parse().ok())
        .or_else(|| std::env::var("TSRS_THREADS").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(1);

    if mode == "check" || mode == "check-mutex" {
        let num_files: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(245);
        let queries_per_file: u32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(2000);
        let reps: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(1);
        let th: usize = args
            .get(5)
            .and_then(|s| s.parse().ok())
            .or_else(|| std::env::var("TSRS_THREADS").ok().and_then(|s| s.parse().ok()))
            .unwrap_or(1);
        if th > 1 {
            let _ = rayon::ThreadPoolBuilder::new().num_threads(th).build_global();
        }
        let g = checker::build_workload(num_files, queries_per_file);
        let t0 = Instant::now();
        let mut last = checker::CheckStats {
            total: 0,
            passed: 0,
            failed: 0,
            cache_hits: 0,
            cache_misses: 0,
            instantiations: 0,
            steps: 0,
            checksum: 0,
        };
        for _ in 0..reps {
            last = if mode == "check-mutex" {
                checker::run_parallel_shared_mutex(&g, th)
            } else {
                checker::run_parallel(&g, th)
            };
        }
        let elapsed_ns = t0.elapsed().as_nanos();
        println!(
            "MODE={mode} threads={th} files={num_files} types={} queries={} repeats={reps} elapsed_ns={elapsed_ns} passed={} failed={} hits={} misses={} insts={} steps={} checksum={}",
            g.types.len(),
            last.total,
            last.passed,
            last.failed,
            last.cache_hits,
            last.cache_misses,
            last.instantiations,
            last.steps,
            last.checksum
        );
        return;
    }

    if threads > 1 {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build_global()
            .expect("rayon pool");
    }

    let (names, texts, total_bytes) = load_corpus(dir);
    let n_files = texts.len();

    match mode {
        "verify-parse" => {
            for i in 0..n_files {
                let (stmts, diags, _idents) = parse_one(&names[i], texts[i]);
                println!("{}\t{}\t{}", names[i], stmts, diags);
            }
        }
        "verify-scan" => {
            for i in 0..n_files {
                let (cnt, _) = scan_one(texts[i]);
                println!("{}\t{}", names[i], cnt);
            }
        }
        "scan" => {
            let t0 = Instant::now();
            let mut total_tokens = 0u64;
            let mut checksum = 0xcbf29ce484222325u64;
            for rep in 0..repeats {
                if threads <= 1 {
                    for &src in &texts {
                        let (cnt, ck) = scan_one(src);
                        if rep == 0 {
                            total_tokens += cnt;
                            checksum = mix64(checksum, ck);
                        } else {
                            checksum = mix64(checksum, cnt);
                        }
                    }
                } else {
                    let res: Vec<(u64, u64)> = texts.par_iter().map(|&src| scan_one(src)).collect();
                    for (cnt, ck) in res {
                        if rep == 0 {
                            total_tokens += cnt;
                            checksum = mix64(checksum, ck);
                        } else {
                            checksum = mix64(checksum, cnt);
                        }
                    }
                }
            }
            let elapsed_ns = t0.elapsed().as_nanos();
            println!(
                "MODE=scan threads={threads} files={n_files} bytes={total_bytes} repeats={repeats} elapsed_ns={elapsed_ns} tokens={total_tokens} checksum={checksum}"
            );
        }
        "parse" => {
            let t0 = Instant::now();
            let mut total_stmts = 0u64;
            let mut total_diags = 0u64;
            let mut total_idents = 0u64;
            let mut checksum = 0xcbf29ce484222325u64;
            for rep in 0..repeats {
                if threads <= 1 {
                    for i in 0..n_files {
                        let (st, dg, id) = parse_one(&names[i], texts[i]);
                        if rep == 0 {
                            total_stmts += st;
                            total_diags += dg;
                            total_idents += id;
                        }
                        checksum = mix64(checksum, st ^ (id << 16));
                    }
                } else {
                    let res: Vec<(u64, u64, u64)> = (0..n_files)
                        .into_par_iter()
                        .map(|i| parse_one(&names[i], texts[i]))
                        .collect();
                    for (st, dg, id) in res {
                        if rep == 0 {
                            total_stmts += st;
                            total_diags += dg;
                            total_idents += id;
                        }
                        checksum = mix64(checksum, st ^ (id << 16));
                    }
                }
            }
            let elapsed_ns = t0.elapsed().as_nanos();
            println!(
                "MODE=parse threads={threads} files={n_files} bytes={total_bytes} repeats={repeats} elapsed_ns={elapsed_ns} stmts={total_stmts} diags={total_diags} idents={total_idents} checksum={checksum}"
            );
        }
        _ => {
            eprintln!("unknown mode: {mode}");
            std::process::exit(1);
        }
    }
}

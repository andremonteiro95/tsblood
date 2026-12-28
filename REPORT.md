# tsblood viability and benchmark report

## Goal and verdict

The goal is to test empirically whether porting `oxc-project/tsrs` (Rust port of TypeScript 7 / `tsgo`, 675,881 LOC across 38 crates) to `anomalyco/blood` (`tsblood`) is viable and worthwhile on throughput, memory, WebAssembly size and speed, incremental check latency, and porting economics.

**Verdict: No-Go for a full `tsrs` rewrite today.**

Blood `0.0.25` matches Rust `1.100.1` on matched checker throughput (`0.976x` to `0.990x` native across 1, 4, and 8 threads; `0.940x` to `0.962x` in WebAssembly), produces smaller matched Wasm binaries (`2.7%` to `4.6%` smaller after `gzip -9`), runs with zero `unsafe` and zero unintended buffer copies (`copies=0`), and checks 1-line body edits `4.5x` to `6.0x` faster (`51.3 ms` vs `233.0 ms` to `305.5 ms`). None of those gains justify a ground-up non-mechanical rewrite of 676k LOC of Rust on a pre-alpha language that forbids user `@interior_mut`, has documented ownership-checker soundness gaps, uses `12%` to `23%` more peak RSS on Slice B, lacks full `wasm32-wasip1` filesystem syscalls and Node N-API tooling, and would break 1:1 upstream tracking against `microsoft/TypeScript`.

A greenfield lightweight TypeScript parser or linter in Blood is viable once Blood stabilizes past `1.0`. A full TypeScript 7 type checker port is not.

## Environment and methodology

All measurements ran on one host with alternating ABBA interleaving (`bench/run.mjs` and `bench/wasm_duel.mjs`), pinned inputs, and hard parity and liveness gates. Raw JSON output is stored in `bench/results/benchmark_summary.json`.

- **Host:** Apple M2 Pro, 10 logical CPUs, 16 GiB RAM, macOS arm64, load average `4.64 / 4.90 / 4.36` during the final run.
- **Toolchains:** `blood 0.0.25 (store vintage #e480e909)`, `rustc 1.100.1` (release profile: `opt-level=3`, `lto="fat"`, `codegen-units=1`, `strip="symbols"`, system allocator on both sides to eliminate allocator confounding), `llvm`/`lld 23.1.8`, `tsgo 7.0.0-dev.20260707.2`, `node v24.22.1` (V8), `bun 1.4.4` (JSC). Blood native binary built with `--opt 3 --lto thin`.
- **Corpus:** Pinned `microsoft/TypeScript` `v5.8.3` `src/compiler` and `src/services` (245 `.ts` files, 256,127 lines, 12,272,643 bytes). Largest file: `src/compiler/checker.ts` (3,078,830 bytes, 25.1% of total bytes).
- **Parity gates (all passed before timing):**
  - Slice A scan: `0` of `245` mismatched files against `tsrs_scanner` (exact 677,814 tokens across all 245 files).
  - Slice A parse: `0` of `245` mismatched files against `tsrs_parser` on top-level statement count (`7,473` statements) and parse diagnostics (`0` errors on both sides).
  - Slice B check: bit-for-bit identical `types` (`2,424`), `queries` (`490,000`), `passed` (`3,499`), `failed` (`486,501`), `cache_hits`, `cache_misses`, `instantiations`, `steps`, and 64-bit FNV checksum across 1, 4, and 8 native threads and freestanding `wasm32-unknown-unknown`.
  - Wasm liveness gate: `T(10 iters) / T(2 iters)` landed between `4.32x` and `4.83x` across all modules and engines, confirming work ran inside the timed region.

## Where time goes in TypeScript 7 (`tsgo` context)

Before comparing slices, we timed `tsgo --extendedDiagnostics` on the same 245-file corpus (308 files including bundled `lib.*.d.ts`, 312,516 lines, median of 3 runs):

| Mode | Parse (ms) | Bind (ms) | Check (ms) | Total (ms) | Check share | Memory (MiB) |
|---|---:|---:|---:|---:|---:|---:|
| `tsgo --singleThreaded` | 164 | 55 | 1,831 | 2,094 | 87.4% | 341.9 |
| `tsgo` (multi-threaded) | 59 | 18 | 878 | 958 | 91.6% | 406.1 |

Type checking accounts for `87%` to `92%` of total compilation wall time. Parsing is `6%` to `8%`. Slice B therefore carries the decisive weight for native performance.

## Slice B: matched checker micro-kernel (1:1 algorithm parity)

Both `blood/tsblood/src/checker.blood` (1,656 LOC including effect and mutex variants) and `rust/tsrs_driver/src/checker.rs` (1,435 LOC) implement the exact same flat 20-byte `TypeEntry` arena, 32-bit `TypeId` handles, hash-consing table, open-addressed `(TypeId, TypeId)` `RelCache`, coinductive recursive subtyping, generic instantiation overlay, and 245-file x 2,000-query workload (`490,000` queries, `2,020,179` recursive steps on 1 thread, `135,707` generic instantiations).

### Native throughput and peak RSS (7 alternating ABBA runs per side)

| Threads | Blood median (range) | Rust median (range) | Blood / Rust | Blood queries/s | Blood peak RSS | Rust peak RSS |
|---|---:|---:|---:|---:|---:|---:|
| 1 | 120.29 ms (116.03 to 136.64) | 121.55 ms (113.61 to 147.97) | 0.990x | 4.07M/s | 57.14 MiB | 46.38 MiB |
| 4 | 43.45 ms (42.02 to 45.29) | 44.11 ms (42.44 to 61.76) | 0.985x | 11.28M/s | 87.67 MiB | 79.58 MiB |
| 8 | 29.15 ms (26.92 to 31.33) | 29.88 ms (28.47 to 36.84) | 0.976x | 16.81M/s | 80.75 MiB | 78.20 MiB |

**Verdict on Slice B speed:** No measurable difference between Blood and Rust at 1, 4, or 8 threads; run-to-run ranges overlap at every thread count. Both scale cleanly (`4.13x` Blood, `4.07x` Rust from 1 to 8 threads on a 10-core M2 Pro). Blood uses `10.8 MiB` (`+23%`) more peak RSS at 1 thread and `8.1 MiB` (`+10%`) more at 4 threads.

**Measured limiter (`blood profile --release --sample`, 395/395 samples mapped, IPC 1.75):** `68.3%` of CPU samples sit in the open-addressed `(TypeId, TypeId)` relation cache (`RelCache.get` `50.6%`, `RelCache.set` `9.9%`, `rel_cache_grow` `7.8%`), driven by random-access cache misses across the hash table. The remaining time sits in recursive structural subtyping (`check_structural_plain` `13.2%`, `is_subtype_plain` `10.6%`). Both Blood and Rust lower to LLVM 23 on the same memory-latency-bound loop, which explains the `0.98x` to `0.99x` parity.

### Blood-specific probes: value copies, typed effects, and shared mutexes

| Probe (490,000 queries) | Threads | Median (range) | vs Blood plain | Buffer copies | Notes |
|---|---:|---:|---:|---:|---|
| Plain (`is_subtype_plain`) | 1 | 120.29 ms (116.03 to 136.64) | 1.000x | 0 | Zero hidden copies with `mut` borrows |
| Effectful stateless (`CheckDiag.Noop` + `fails`) | 1 | 127.21 ms (122.71 to 137.54) | 1.058x | 0 | `+5.8%` from `fails` propagation branches |
| Effectful stateful (`CheckDiag.AtomicCount`) | 1 | 129.17 ms (126.85 to 143.02) | 1.074x | 0 | 248,724 atomic mismatch callbacks |
| Effectful stateless (`CheckDiag.Noop` + `fails`) | 4 | 43.96 ms (43.20 to 44.19) | 1.012x | 0 | Within noise of 4t plain (`43.45 ms`) |
| Effectful stateful (`CheckDiag.AtomicCount`) | 4 | 59.30 ms (49.76 to 64.55) | 1.365x | 0 | 335,040 cross-core increments on one atomic |
| Naive value-copy anti-pattern (per-file `.clone()`) | 1 | 147.69 ms (146.78 to 147.75) | 1.228x | 980 | 4 buffer copies/file + colder `RelCache` |
| Blood `Shared<Mutex<RelCache>>` | 4 | 221.88 ms (210.00 to 227.20) | 5.107x | 0 | Lock contention dominates (Rust `Mutex`: `288.79 ms`) |

Three findings stand out:
1. Idiomatic Blood (`mut` parameters, flat `u32`-indexed arenas, `[i]` indexing) incurs **zero** buffer copies (`copies=0` measured via `std.perf.buffer_copies()`). Cloning state across helper boundaries immediately shows up in `buffer_copies` (`980` copies, `+22.8%` latency).
2. Blood's `needs` service layer is resolved at compile time with negligible dispatch cost; propagating `fails { DepthExceeded }` through deep recursion added `~5.8%` on 1 thread and `~1.2%` on 4 threads.
3. Lexical immutable borrowing of `SharedTypeGraph` inside `std.tasks.run_workers` worked with zero copies and zero refcounting, while `Shared<Mutex<RelCache>>` confirmed that a single locked global relation cache degrades 4-thread checking by `5.1x` in Blood and `6.5x` in Rust.

## Slice A: scanner, flat-arena AST, and parser vs real `tsrs`

`blood/tsblood` (Slice A: 4,388 LOC across `kind.blood`, `ast.blood`, `scanner.blood`, `parser*.blood`) parses the full 245-file corpus (`12.27 MB`, `1,105,779` flat 28-byte AST nodes, `7,473` top-level statements, `0` diagnostics) against the real `tsrs_scanner` and `tsrs_parser` crates (55,666 LOC of Rust).

**Scope caveat (read before comparing Slice A numbers):** Real `tsrs_parser` does strictly more work per file than our Slice A port. It records JSDoc comment ranges, collects external module references, unescapes string and identifier literals into arena strings, and checks full Unicode 15.1 XID tables (`unicode-id-start`). `tsblood` Slice A builds the full flat TypeScript AST with byte-offset slices and ASCII/UTF-8 fast paths. Slice A timings therefore compare `tsblood`'s flat-arena architecture against production `tsrs`, not identical feature sets.

### Native throughput and peak RSS (7 alternating ABBA runs per side)

| Workload | Threads | Repeats | Blood median (range) | Blood throughput | Rust `tsrs` median (range) | Rust throughput | Blood / Rust | Blood RSS | Rust RSS |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Scan | 1 | 3 | 56.01 ms (54.91 to 57.36) | 657 MB/s (13,123 f/s) | 67.93 ms (67.07 to 69.41) | 542 MB/s (10,820 f/s) | 0.825x | 15.03 MiB | 65.81 MiB |
| Scan | 4 | 5 | 25.72 ms (25.52 to 25.99) | 2,386 MB/s (47,628 f/s) | 40.20 ms (39.83 to 40.55) | 1,526 MB/s (30,473 f/s) | 0.640x | 15.23 MiB | 99.77 MiB |
| Scan | 8 | 5 | 16.92 ms (16.28 to 20.24) | 3,627 MB/s (72,400 f/s) | 33.45 ms (32.28 to 36.44) | 1,834 MB/s (36,622 f/s) | 0.506x | 15.39 MiB | 100.03 MiB |
| Parse | 1 | 3 | 129.36 ms (124.69 to 132.82) | 285 MB/s (5,682 f/s) | 139.95 ms (137.17 to 143.85) | 263 MB/s (5,252 f/s) | 0.924x | 39.23 MiB | 32.13 MiB |
| Parse | 4 | 5 | 60.50 ms (57.62 to 76.16) | 1,014 MB/s (20,248 f/s) | 88.38 ms (81.77 to 177.73) | 694 MB/s (13,861 f/s) | 0.685x | 46.44 MiB | 38.77 MiB |
| Parse | 8 | 5 | 61.28 ms (57.16 to 67.75) | 1,001 MB/s (19,990 f/s) | 73.83 ms (72.88 to 85.58) | 831 MB/s (16,592 f/s) | 0.830x | 50.02 MiB | 47.98 MiB |

**Measured limiters:**
- **1-thread parse (`blood profile`, IPC `3.63`, `copies=0`, `allocs=1,374/pass`):** Compute-bound on recursive descent and token dispatch.
- **4-thread to 8-thread parse plateau:** Amdahl's Law straggler. `src/compiler/checker.ts` is `3,078,830` bytes (`25.1%` of the corpus). At `285 MB/s`, parsing `checker.ts` alone takes `10.8 ms/pass` (`54.1 ms` for 5 repeats). Blood 8-thread median (`61.28 ms`, min `57.16 ms`) sits within `5.6%` to `13%` of that single-file ceiling.
- **Scheduler tuning finding:** Blood's default `std.tasks.par_map` uses static contiguous chunks. Because `checker.ts`, `binder.ts`, and `emitter.ts` sit together alphabetically, static `par_map` initially ran in `130.60 ms` on 4 threads (`1.56x` slower than Rayon). Switching to work-stealing `std.tasks.par_map_dynamic(files, 1)` cut 4-thread parse time by `2.16x` to `60.50 ms` and 8-thread scan time by `1.92x` to `16.92 ms`.

## WebAssembly binary size and runtime speed

All modules compiled to freestanding `wasm32-unknown-unknown` with `0` host imports, stripped `name` sections, `+simd128`, and a 1 MiB stack (`--stack-first -zstack-size=1048576`). Compression used `gzip -9 -n`. No `wasm-opt` pass was applied to either side.

### Binary size (bytes)

| Module pair | Build | Blood raw | Rust raw | Raw delta | Blood gzip | Rust gzip | Gzip delta |
|---|---|---:|---:|---:|---:|---:|---:|
| **Slice B only (1:1 matched)** | `opt 3` | 46,571 | 50,508 | -7.8% | 18,175 | 19,057 | -4.6% |
| **Slice B only (1:1 matched)** | `opt z` | 38,464 | 40,756 | -5.6% | 15,925 | 16,372 | -2.7% |
| Slice A+B (scope differs; Rust links full `tsrs_parser` + ICU) | `opt 3` | 170,937 | 1,291,903 | -86.8% | 51,035 | 316,372 | -83.9% |
| Slice A+B (scope differs; Rust links full `tsrs_parser` + ICU) | `opt z` | 88,891 | 585,042 | -84.8% | 32,332 | 203,676 | -84.1% |

On identical code (Slice B), Blood produces `5.6%` to `7.8%` smaller raw Wasm and `2.7%` to `4.6%` smaller gzipped Wasm than Rust (`lto="fat"`, `panic="abort"`, `strip="symbols"`). The large gap on the combined module is dominated by `tsrs`'s Unicode/ICU tables and 21k LOC of diagnostic message strings, not compiler overhead.

### Wasm runtime speed (10 ABBA samples per side, `opt 3` modules)

| Workload | Engine | Blood median (range) | Rust median (range) | Blood / Rust | Checksum match |
|---|---|---:|---:|---:|---|
| **Slice B check** (40 files x 500 q x 3 iters) | Node v24 (V8) | 22.51 ms (21.53 to 22.80) | 23.41 ms (22.49 to 23.90) | 0.962x | Exact equal |
| **Slice B check** (40 files x 500 q x 3 iters) | Bun 1.4.4 (JSC) | 21.52 ms (20.72 to 22.17) | 22.89 ms (22.52 to 23.67) | 0.940x | Exact equal |
| Slice A scan (`scanner.ts` 219 KB x 20) | Node v24 (V8) | 11.39 ms (11.31 to 11.89) | 11.66 ms (11.55 to 12.21) | 0.977x | Scope differs |
| Slice A scan (`scanner.ts` 219 KB x 20) | Bun 1.4.4 (JSC) | 12.66 ms (12.43 to 12.91) | 11.06 ms (10.79 to 11.52) | 1.145x | Scope differs |
| Slice A parse (`scanner.ts` 219 KB x 10) | Node v24 (V8) | 10.22 ms (9.90 to 10.47) | 11.68 ms (11.23 to 12.03) | 0.875x | Scope differs |
| Slice A parse (`scanner.ts` 219 KB x 10) | Bun 1.4.4 (JSC) | 10.52 ms (10.24 to 10.71) | 10.97 ms (10.51 to 11.27) | 0.959x | Scope differs |

## Incremental check latency (`blood check` vs `cargo check`)

Measured wall-clock command latency across 5 runs (warm no-op) and 7 runs (1-line function-body edit inside `checker.blood` / `checker.rs` / `tsrs_parser/src/parser_1.rs`):

| Scenario | `blood check` (`tsblood`, 6.2k LOC) | `cargo check` (`tsrs_driver`, 1.7k LOC + `tsrs` deps) | `cargo check -p tsrs_parser` (`.refs/tsrs`) | Speedup (`blood` vs `cargo`) |
|---|---:|---:|---:|---:|
| Warm no-op (n=5) | 7.68 ms (7.21 to 8.54) | 56.25 ms (54.70 to 58.48) | 67.70 ms (65.75 to 68.70) | 7.3x to 8.8x |
| 1-line body edit (n=7) | 51.26 ms (47.10 to 58.23) | 305.49 ms (164.56 to 353.28) | 232.99 ms (225.75 to 308.28) | 4.5x to 6.0x |

Blood's query-backed incremental checker and cached test runner (`blood test` skipped unchanged tests on every edit) are substantially faster than Cargo's crate-level rebuild loop.

## Compiler and language friction log

Every friction item encountered directly during this build:

1. **No user `@interior_mut` (architectural blocker for mechanical porting):** Blood restricts `@interior_mut` to `std` and compiler realms. `tsrs` relies on `P<T>` arena pointers plus `Cell`, `RefCell`, `OvCell`, `OvExact`, `GoMap`, and `sharedgraph` copy-on-write across 115k LOC of `tsrs_checker`. Every lazy-populated AST/Symbol/Type field must be redesigned around flat arenas and explicit `mut` state threading.
2. **Parallel service restriction (`service_wiring`):** Providing a non-`shareable` service (`provide { CheckDiag.Noop }`) inside a `std.tasks.run_workers` closure was rejected even though the layer was constructed locally inside the worker and not captured from outside. Fix required declaring `pub shareable service CheckDiag`.
3. **Static chunking default in `std.tasks.par_map`:** Default `par_map` splits slices into contiguous equal-count ranges, causing `2.16x` straggler slowdown on skewed file sizes (`checker.ts` = 25% of corpus). Required discovering and switching to `std.tasks.par_map_dynamic(slice, 1)`.
4. **Overflow and bounds traps stay active in release builds:** `blood profile --static` reported `360` surviving trap calls (`9.6%` of call sites), including `40` in `Scanner.scan` and `25` in `check_structural_plain`. Hot hashing/wrapping functions require explicit `@overflow(wrap)` annotations.
5. **Pre-alpha stability and ownership-checker gaps:** `blood 0.0.25` carries no backward-compatibility guarantee before `1.0`, and `.github/SECURITY.md` notes known gaps in the ownership checker.
6. **Production ecosystem gaps for a TypeScript compiler:**
   - `wasm32-wasip1` in Blood currently links no filesystem syscalls (`docs/targets.md`), whereas `@tsrs/wasm` ships a full WASI Preview 1 CLI/host filesystem.
   - No pluggable global allocator (`tsrs` relies on `mimalloc-safe` v3 with `no_thp` to control multi-threaded arena RSS).
   - No Node N-API binding generator (needed for `tsrs`'s Node API and `oxlint` type-aware integration).
   - No pinned Unicode 15.1 `unicode-id-start`, ICU normalizer, or `dragonbox_ecma` float-to-string packages matching TypeScript 7 conformance tables.
7. **Positive ergonomics notes:** Zero compiler crashes or ICEs across 6.2k LOC of Blood; helpful diagnostics with targeted hints; `std.perf.buffer_copies()` and `blood profile --sample --static` are built into the toolchain and pinpointed our exact limiters without external setup.

## Full-port economics extrapolation

| Component | `tsrs` Rust LOC | Rewrite nature in Blood | Estimated Blood LOC | Estimated effort |
|---|---:|---|---:|---:|
| `tsrs_core` + `tsrs_diagnostics` + `tsrs_spanmap` + `tsrs_vfs` | 81,908 | Partial redesign (flat arenas, Unicode/ICU/float tables) | ~55k | 2 to 3 eng-months |
| `tsrs_scanner` + `tsrs_ast` + `tsrs_parser` + `tsrs_binder` | 61,060 | Flat-arena redesign (no `P<Node>`/`rare_tail`, full JSDoc) | ~42k | 3 to 4 eng-months |
| `tsrs_checker` + `tsrs_pseudochecker` | 116,220 | Full redesign (eliminate `Cell`/`RefCell`/`GoMap`/`OvExact`) | ~95k | 7 to 12 eng-months |
| `tsrs_compiler` + `tsrs_module` + `tsrs_transformers` + `tsrs_printer` + `tsrs_declarations` | 72,334 | Redesign over flat AST handles | ~55k | 3 to 5 eng-months |
| `tsrs_ls` + `tsrs_lsp` + `tsrs_lsproto` + `tsrs_project` + `tsrs_incremental` + `tsrs_lint` + `tsrs_api*` + CLI/Wasm | 344,359 | Redesign + FFI/WASI/N-API host plumbing | ~210k | 5 to 8 eng-months |
| **Total (full `tsrs` parity)** | **675,881** | **Non-mechanical architectural rewrite** | **~457k** | **20 to 32 eng-months** |

**LLM token and cost extrapolation (inferred from our session rate):**
- Writing and verifying ~4.5k LOC of Blood for Slice A + Slice B (without conformance test suites or JSDoc/Unicode edge cases) consumed ~1 agent session.
- Scaling linearly by ~100x LOC and applying a `1.5x` to `2.5x` multiplier for non-mechanical checker redesign and ~15,000+ TypeScript conformance test debugging cycles yields **1.5B to 3.5B total LLM tokens** (`~$15k` to `$45k` in model compute) plus `20` to `32` engineer-months of architecture, conformance verification, and Blood pre-1.0 churn.
- Because Blood delivers parity (`~1%` to `2%` difference) rather than a step-change speedup on the 90%-dominant type checker, the return on investment is strongly negative.

## Reproducing these results

```sh
# 1. Verify Blood unit tests and workspace check
~/.blood/bin/blood test && ~/.blood/bin/blood check

# 2. Run the full reproducible benchmark suite (parity gates, native 1/4/8t ABBA, RSS, Wasm V8+JSC, incremental check, tsgo context)
node bench/run.mjs

# 3. Inspect raw structured results
cat bench/results/benchmark_summary.json
```

#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { readFileSync, statSync } from "node:fs";
import { performance } from "node:perf_hooks";

const P = 0x100000001b3n;
const U64_MASK = 0xffffffffffffffffn;

function gzipSize(path) {
  const out = execFileSync("gzip", ["-9", "-n", "-c", path], { maxBuffer: 64 * 1024 * 1024 });
  return out.length;
}

function loadWasm(path) {
  const buf = readFileSync(path);
  const mod = new WebAssembly.Module(buf);
  const imports = WebAssembly.Module.imports(mod);
  if (imports.length !== 0) {
    throw new Error(`${path}: expected 0 host imports, got ${imports.length}`);
  }
  const nameSections = WebAssembly.Module.customSections(mod, "name");
  const inst = new WebAssembly.Instance(mod, {});
  return {
    path,
    rawBytes: buf.length,
    gzipBytes: gzipSize(path),
    imports: imports.length,
    nameSections: nameSections.length,
    exports: inst.exports,
  };
}

function allocCopy(mod, bytes) {
  const alloc = mod.exports.blood_alloc || mod.exports.bench_alloc;
  const free = mod.exports.blood_free || mod.exports.bench_free;
  const ptr = mod.exports.blood_alloc ? alloc(bytes.length, 1) : alloc(bytes.length);
  const mem = new Uint8Array(mod.exports.memory.buffer);
  mem.set(bytes, ptr);
  return { ptr, free };
}

function median(arr) {
  const s = [...arr].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}

function summarize(samplesMs) {
  const s = [...samplesMs].sort((a, b) => a - b);
  return {
    n: s.length,
    median_ms: median(s),
    min_ms: s[0],
    max_ms: s[s.length - 1],
  };
}

function runAbba(name, fnA, fnB, { warmups = 3, pairs = 7, requireEqualChecksum = true } = {}) {
  let ckA0 = null;
  let ckB0 = null;
  for (let i = 0; i < warmups; i++) {
    ckA0 = BigInt.asUintN(64, fnA(i));
    ckB0 = BigInt.asUintN(64, fnB(i));
    if (requireEqualChecksum && ckA0 !== ckB0) {
      throw new Error(`${name}: checksum mismatch during warmup: blood=${ckA0} rust=${ckB0}`);
    }
  }
  const aTimes = [];
  const bTimes = [];
  for (let p = 0; p < pairs; p++) {
    const order = p % 2 === 0 ? ["A", "B", "B", "A"] : ["B", "A", "A", "B"];
    for (let step = 0; step < order.length; step++) {
      const seed = p * 16 + step + 100;
      const t0 = performance.now();
      const ck = BigInt.asUintN(64, order[step] === "A" ? fnA(seed) : fnB(seed));
      const dt = performance.now() - t0;
      if (order[step] === "A") aTimes.push(dt);
      else bTimes.push(dt);
      if (ck === 0xdeadbeefdeadbeefn) throw new Error(`${name}: rejected sentinel`);
    }
  }
  return {
    name,
    checksum_blood: ckA0.toString(),
    checksum_rust: ckB0.toString(),
    checksums_equal: ckA0 === ckB0,
    blood: summarize(aTimes),
    rust: summarize(bTimes),
    ratio_blood_over_rust: median(aTimes) / median(bTimes),
  };
}

function checkLiveness(label, fn) {
  const t1Start = performance.now();
  fn(1, 2);
  const t1 = performance.now() - t1Start;
  const t5Start = performance.now();
  fn(2, 10);
  const t5 = performance.now() - t5Start;
  const ratio = t5 / Math.max(t1, 0.001);
  return { label, t_2_ms: t1, t_10_ms: t5, scale_ratio: ratio, ok: ratio >= 3.5 && ratio <= 6.8 };
}

function main() {
  const runtime = typeof Bun !== "undefined" ? `bun ${Bun.version} (JSC)` : `node ${process.version} (V8)`;

  const modules = {
    blood_check_opt3: loadWasm("target/tsblood_check_opt3.wasm"),
    blood_check_optz: loadWasm("target/tsblood_check_optz.wasm"),
    rust_check_opt3: loadWasm("target/tsrs_check_opt3.wasm"),
    rust_check_optz: loadWasm("target/tsrs_check_optz.wasm"),
    blood_full_opt3: loadWasm("target/tsblood_opt3.wasm"),
    blood_full_optz: loadWasm("target/tsblood_optz.wasm"),
    rust_full_opt3: loadWasm("target/tsrs_opt3.wasm"),
    rust_full_optz: loadWasm("target/tsrs_optz.wasm"),
  };

  const sizes = {};
  for (const [k, m] of Object.entries(modules)) {
    sizes[k] = {
      raw_bytes: m.rawBytes,
      gzip_bytes: m.gzipBytes,
      imports: m.imports,
      name_sections: m.nameSections,
    };
  }

  // Real TypeScript file for scan & parse Wasm benchmark: TypeScript's scanner.ts (~112 KB)
  const fixturePath = ".refs/corpus/typescript/src/compiler/scanner.ts";
  const fixtureBytes = readFileSync(fixturePath);

  const bFull = modules.blood_full_opt3;
  const rFull = modules.rust_full_opt3;
  const bCheck = modules.blood_check_opt3;
  const rCheck = modules.rust_check_opt3;

  const bBuf = allocCopy(bFull, fixtureBytes);
  const rBuf = allocCopy(rFull, fixtureBytes);

  // 1. Matched Slice B checker in Wasm (40 files x 500 queries = 20,000 queries per iter, 3 iters)
  const checkDuel = runAbba(
    "slice_b_check_wasm",
    (seed) => bCheck.exports.tsb_check(40, 500, seed, 3),
    (seed) => rCheck.exports.tsb_check(40, 500, seed, 3),
    { warmups: 2, pairs: 5, requireEqualChecksum: true }
  );

  // 2. Scanner in Wasm over real scanner.ts (20 iters per sample -> ~2.2 MB scanned per sample)
  const scanDuel = runAbba(
    "slice_a_scan_wasm",
    (seed) => bFull.exports.tsb_scan(bBuf.ptr, fixtureBytes.length, seed, 20),
    (seed) => rFull.exports.tsb_scan(rBuf.ptr, fixtureBytes.length, seed, 20),
    { warmups: 2, pairs: 5, requireEqualChecksum: false }
  );

  // 3. Parser in Wasm over real scanner.ts (10 iters per sample -> ~1.1 MB parsed per sample)
  const parseDuel = runAbba(
    "slice_a_parse_wasm",
    (seed) => bFull.exports.tsb_parse(bBuf.ptr, fixtureBytes.length, seed, 10),
    (seed) => rFull.exports.tsb_parse(rBuf.ptr, fixtureBytes.length, seed, 10),
    { warmups: 2, pairs: 5, requireEqualChecksum: false }
  );

  // Liveness verification on Slice B (2 iters vs 10 iters -> expect ~5x)
  const liveness = [
    checkLiveness("blood_check", (seed, iters) => bCheck.exports.tsb_check(20, 400, seed, iters)),
    checkLiveness("rust_check", (seed, iters) => rCheck.exports.tsb_check(20, 400, seed, iters)),
    checkLiveness("blood_parse", (seed, iters) => bFull.exports.tsb_parse(bBuf.ptr, fixtureBytes.length, seed, iters * 2)),
    checkLiveness("rust_parse", (seed, iters) => rFull.exports.tsb_parse(rBuf.ptr, fixtureBytes.length, seed, iters * 2)),
  ];

  bBuf.free(bBuf.ptr, fixtureBytes.length);
  rBuf.free(rBuf.ptr, fixtureBytes.length);

  const out = {
    runtime,
    fixture: { path: fixturePath, bytes: fixtureBytes.length },
    sizes,
    workloads: {
      slice_b_check: checkDuel,
      slice_a_scan: scanDuel,
      slice_a_parse: parseDuel,
    },
    liveness,
  };
  console.log(JSON.stringify(out, null, 2));
}

main();

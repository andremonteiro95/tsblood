#!/usr/bin/env node
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { performance } from "node:perf_hooks";

const BLOOD_BIN = `${process.env.HOME}/.blood/bin/blood`;
const TSBLOOD_BIN = "./target/tsblood";
const TSRS_BIN = "./rust/target/release/tsrs_driver";
const TSGO_BIN = "./.refs/tsgo/node_modules/.bin/tsgo";
const CORPUS_DIR = ".refs/corpus/typescript/src";

function runCmd(cmd, args, opts = {}) {
  const res = spawnSync(cmd, args, {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    ...opts,
  });
  if (res.status !== 0 && !opts.allowFailure) {
    throw new Error(`Command failed (${res.status}): ${cmd} ${args.join(" ")}\n${res.stderr}\n${res.stdout}`);
  }
  return res;
}

function parseKvLine(stdout) {
  const line = stdout.trim().split("\n").reverse().find((l) => l.startsWith("MODE="));
  if (!line) throw new Error(`No MODE= line in output:\n${stdout}`);
  const obj = {};
  for (const tok of line.split(/\s+/)) {
    const eq = tok.indexOf("=");
    if (eq === -1) continue;
    const k = tok.slice(0, eq);
    const v = tok.slice(eq + 1);
    obj[k] = /^\d+$/.test(v) ? Number(v) : v;
  }
  return obj;
}

function median(arr) {
  const s = [...arr].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}

function statsMs(arr) {
  const s = [...arr].sort((a, b) => a - b);
  return {
    n: s.length,
    median_ms: Number(median(s).toFixed(2)),
    min_ms: Number(s[0].toFixed(2)),
    max_ms: Number(s[s.length - 1].toFixed(2)),
  };
}

function runTimedWithRss(cmd, args, env = {}) {
  const res = runCmd("/usr/bin/time", ["-l", cmd, ...args], {
    env: { ...process.env, ...env },
  });
  const kv = parseKvLine(res.stdout);
  const rssMatch = res.stderr.match(/(\d+)\s+maximum resident set size/);
  const rssBytes = rssMatch ? Number(rssMatch[1]) : null;
  return { kv, rssBytes, elapsedMs: kv.elapsed_ns / 1e6 };
}

function abbaNative(label, runBlood, runRust, { runs = 7, checkParity = null } = {}) {
  // 1 warmup each
  const wB = runBlood();
  const wR = runRust();
  if (checkParity) checkParity(wB.kv, wR.kv);

  const bTimes = [];
  const rTimes = [];
  const bRss = [];
  const rRss = [];
  let lastB = wB.kv;
  let lastR = wR.kv;

  for (let i = 0; i < runs; i++) {
    if (i % 2 === 0) {
      const b = runBlood();
      const r = runRust();
      bTimes.push(b.elapsedMs);
      rTimes.push(r.elapsedMs);
      if (b.rssBytes) bRss.push(b.rssBytes);
      if (r.rssBytes) rRss.push(r.rssBytes);
      lastB = b.kv;
      lastR = r.kv;
    } else {
      const r = runRust();
      const b = runBlood();
      rTimes.push(r.elapsedMs);
      bTimes.push(b.elapsedMs);
      if (b.rssBytes) bRss.push(b.rssBytes);
      if (r.rssBytes) rRss.push(r.rssBytes);
      lastB = b.kv;
      lastR = r.kv;
    }
  }

  const bStat = statsMs(bTimes);
  const rStat = statsMs(rTimes);
  return {
    label,
    blood: {
      ...bStat,
      rss_mib_median: bRss.length ? Number((median(bRss) / (1024 * 1024)).toFixed(2)) : null,
      rss_mib_max: bRss.length ? Number((Math.max(...bRss) / (1024 * 1024)).toFixed(2)) : null,
      meta: lastB,
    },
    rust: {
      ...rStat,
      rss_mib_median: rRss.length ? Number((median(rRss) / (1024 * 1024)).toFixed(2)) : null,
      rss_mib_max: rRss.length ? Number((Math.max(...rRss) / (1024 * 1024)).toFixed(2)) : null,
      meta: lastR,
    },
    ratio_blood_over_rust: Number((bStat.median_ms / rStat.median_ms).toFixed(3)),
  };
}

function benchSingle(label, fn, runs = 7) {
  const w = fn();
  const times = [];
  const rsses = [];
  let meta = w.kv;
  for (let i = 0; i < runs; i++) {
    const r = fn();
    times.push(r.elapsedMs);
    if (r.rssBytes) rsses.push(r.rssBytes);
    meta = r.kv;
  }
  return {
    label,
    ...statsMs(times),
    rss_mib_median: rsses.length ? Number((median(rsses) / (1024 * 1024)).toFixed(2)) : null,
    meta,
  };
}

function measureIncrementalCheck() {
  const results = {};

  // Warm no-op check
  const noopBlood = [];
  const noopCargoDriver = [];
  const noopCargoTsrs = [];
  runCmd(BLOOD_BIN, ["check"]);
  runCmd("cargo", ["check"], { cwd: "rust" });
  runCmd("cargo", ["check", "-p", "tsrs_parser"], { cwd: ".refs/tsrs" });

  for (let i = 0; i < 5; i++) {
    let t0 = performance.now();
    runCmd(BLOOD_BIN, ["check"]);
    noopBlood.push(performance.now() - t0);

    t0 = performance.now();
    runCmd("cargo", ["check"], { cwd: "rust" });
    noopCargoDriver.push(performance.now() - t0);

    t0 = performance.now();
    runCmd("cargo", ["check", "-p", "tsrs_parser"], { cwd: ".refs/tsrs" });
    noopCargoTsrs.push(performance.now() - t0);
  }
  results.noop = {
    blood_check: statsMs(noopBlood),
    cargo_check_tsrs_driver: statsMs(noopCargoDriver),
    cargo_check_tsrs_parser: statsMs(noopCargoTsrs),
  };

  // 1-line function body edit alternating benchmark
  const bloodFile = "blood/tsblood/src/checker.blood";
  const rustDriverFile = "rust/tsrs_driver/src/checker.rs";
  const tsrsParserFile = ".refs/tsrs/crates/tsrs_parser/src/parser_1.rs";

  const origBlood = readFileSync(bloodFile, "utf8");
  const origRustDriver = readFileSync(rustDriverFile, "utf8");
  const origTsrsParser = readFileSync(tsrsParserFile, "utf8");

  const editBlood = [];
  const editRustDriver = [];
  const editTsrsParser = [];

  try {
    for (let i = 0; i < 7; i++) {
      // Edit a body constant comment/expression in blood/tsblood/src/checker.blood
      const markerB = "pub fn RelCache.with_capacity(cap_pow2: u64) -> RelCache {\n";
      const patchedB = origBlood.replace(
        markerB,
        `${markerB}    let _inc_probe: u64 = ${i + 1}u64\n`
      );
      writeFileSync(bloodFile, patchedB);
      let t0 = performance.now();
      runCmd(BLOOD_BIN, ["check"]);
      editBlood.push(performance.now() - t0);

      // Edit a body expression in rust/tsrs_driver/src/checker.rs
      const markerR = "    pub fn with_capacity(cap_pow2: usize) -> Self {\n";
      const patchedR = origRustDriver.replace(
        markerR,
        `${markerR}        let _inc_probe: usize = ${i + 1};\n`
      );
      writeFileSync(rustDriverFile, patchedR);
      t0 = performance.now();
      runCmd("cargo", ["check"], { cwd: "rust" });
      editRustDriver.push(performance.now() - t0);

      // Edit a body expression in .refs/tsrs/crates/tsrs_parser/src/parser_1.rs
      const markerP = "pub fn new_parser() -> Parser {\n";
      const patchedP = origTsrsParser.replace(
        markerP,
        `${markerP}    let _inc_probe: usize = ${i + 1};\n`
      );
      writeFileSync(tsrsParserFile, patchedP);
      t0 = performance.now();
      runCmd("cargo", ["check", "-p", "tsrs_parser"], { cwd: ".refs/tsrs" });
      editTsrsParser.push(performance.now() - t0);
    }
  } finally {
    writeFileSync(bloodFile, origBlood);
    writeFileSync(rustDriverFile, origRustDriver);
    writeFileSync(tsrsParserFile, origTsrsParser);
    // Re-sync stores to clean state
    runCmd(BLOOD_BIN, ["check"]);
  }

  results.one_line_body_edit = {
    blood_check_tsblood: statsMs(editBlood),
    cargo_check_tsrs_driver: statsMs(editRustDriver),
    cargo_check_tsrs_parser_workspace: statsMs(editTsrsParser),
  };
  return results;
}

function measureTsgoContext() {
  mkdirSync("bench/results", { recursive: true });
  const tsconfigPath = "bench/results/tsconfig_corpus.json";
  writeFileSync(
    tsconfigPath,
    JSON.stringify(
      {
        compilerOptions: {
          target: "ES2022",
          module: "ESNext",
          noEmit: true,
          skipLibCheck: true,
          types: [],
        },
        include: ["../../.refs/corpus/typescript/src/**/*.ts"],
      },
      null,
      2
    )
  );

  function parseTsgoDiag(text) {
    const pick = (re) => {
      const m = text.match(re);
      return m ? Number(m[1]) : null;
    };
    return {
      files: pick(/Files:\s+(\d+)/),
      lines: pick(/Lines:\s+(\d+)/),
      types: pick(/Types:\s+(\d+)/),
      instantiations: pick(/Instantiations:\s+(\d+)/),
      memory_k: pick(/Memory used:\s+(\d+)K/),
      parse_s: pick(/Parse time:\s+([\d.]+)s/),
      bind_s: pick(/Bind time:\s+([\d.]+)s/),
      check_s: pick(/Check time:\s+([\d.]+)s/),
      total_s: pick(/Total time:\s+([\d.]+)s/),
    };
  }

  const singleRuns = [];
  const multiRuns = [];
  for (let i = 0; i < 3; i++) {
    const r1 = runCmd(TSGO_BIN, ["--singleThreaded", "--extendedDiagnostics", "-p", tsconfigPath], {
      allowFailure: true,
    });
    singleRuns.push(parseTsgoDiag(r1.stdout + "\n" + r1.stderr));
    const r2 = runCmd(TSGO_BIN, ["--extendedDiagnostics", "-p", tsconfigPath], {
      allowFailure: true,
    });
    multiRuns.push(parseTsgoDiag(r2.stdout + "\n" + r2.stderr));
  }
  return {
    single_threaded_median: {
      parse_ms: Number((median(singleRuns.map((x) => x.parse_s)) * 1000).toFixed(1)),
      bind_ms: Number((median(singleRuns.map((x) => x.bind_s)) * 1000).toFixed(1)),
      check_ms: Number((median(singleRuns.map((x) => x.check_s)) * 1000).toFixed(1)),
      total_ms: Number((median(singleRuns.map((x) => x.total_s)) * 1000).toFixed(1)),
      memory_mib: Number((median(singleRuns.map((x) => x.memory_k)) / 1024).toFixed(1)),
      files: singleRuns[0].files,
      lines: singleRuns[0].lines,
    },
    multi_threaded_median: {
      parse_ms: Number((median(multiRuns.map((x) => x.parse_s)) * 1000).toFixed(1)),
      bind_ms: Number((median(multiRuns.map((x) => x.bind_s)) * 1000).toFixed(1)),
      check_ms: Number((median(multiRuns.map((x) => x.check_s)) * 1000).toFixed(1)),
      total_ms: Number((median(multiRuns.map((x) => x.total_s)) * 1000).toFixed(1)),
      memory_mib: Number((median(multiRuns.map((x) => x.memory_k)) / 1024).toFixed(1)),
      files: multiRuns[0].files,
      lines: multiRuns[0].lines,
    },
  };
}

function main() {
  mkdirSync("bench/results", { recursive: true });
  const envInfo = {
    timestamp: new Date().toISOString(),
    cpu: runCmd("sysctl", ["-n", "machdep.cpu.brand_string"]).stdout.trim(),
    logical_cpus: Number(runCmd("sysctl", ["-n", "hw.logicalcpu"]).stdout.trim()),
    mem_gib: Number(runCmd("sysctl", ["-n", "hw.memsize"]).stdout.trim()) / 1024 ** 3,
    uptime: runCmd("uptime", []).stdout.trim(),
    blood_version: runCmd(BLOOD_BIN, ["--version"]).stdout.trim(),
    rustc_version: runCmd("rustc", ["--version"]).stdout.trim(),
    tsgo_version: runCmd(TSGO_BIN, ["--version"]).stdout.trim(),
    node_version: process.version,
    bun_version: runCmd("bun", ["--version"]).stdout.trim(),
  };

  console.error("1/6 Verifying Slice A parity against real tsrs...");
  const bScan = runCmd(TSBLOOD_BIN, ["verify-scan", CORPUS_DIR]).stdout;
  const rScan = runCmd(TSRS_BIN, ["verify-scan", CORPUS_DIR]).stdout;
  if (bScan !== rScan) throw new Error("Slice A scan parity FAILED!");
  const bParse = runCmd(TSBLOOD_BIN, ["verify-parse", CORPUS_DIR]).stdout;
  const rParse = runCmd(TSRS_BIN, ["verify-parse", CORPUS_DIR]).stdout;
  if (bParse !== rParse) throw new Error("Slice A parse parity FAILED!");
  const parityFiles = bParse.trim().split("\n").length;

  console.error("2/6 Running Slice A ABBA benchmarks (1, 4, 8 threads)...");
  const sliceA = {};
  for (const th of [1, 4, 8]) {
    const reps = th === 1 ? 3 : 5;
    sliceA[`scan_${th}t`] = abbaNative(
      `slice_a_scan_${th}t`,
      () => runTimedWithRss(TSBLOOD_BIN, ["scan", CORPUS_DIR, String(reps)], { BLOOD_THREADS: String(th) }),
      () => runTimedWithRss(TSRS_BIN, ["scan", CORPUS_DIR, String(reps), String(th)]),
      {
        runs: 7,
        checkParity: (b, r) => {
          if (b.tokens !== r.tokens) throw new Error(`Scan token mismatch: ${b.tokens} vs ${r.tokens}`);
        },
      }
    );
    sliceA[`parse_${th}t`] = abbaNative(
      `slice_a_parse_${th}t`,
      () => runTimedWithRss(TSBLOOD_BIN, ["parse", CORPUS_DIR, String(reps)], { BLOOD_THREADS: String(th) }),
      () => runTimedWithRss(TSRS_BIN, ["parse", CORPUS_DIR, String(reps), String(th)]),
      {
        runs: 7,
        checkParity: (b, r) => {
          if (b.stmts !== r.stmts || b.diags !== r.diags) {
            throw new Error(`Parse parity mismatch: stmts ${b.stmts}/${r.stmts}, diags ${b.diags}/${r.diags}`);
          }
        },
      }
    );
  }

  console.error("3/6 Running Slice B ABBA benchmarks (1, 4, 8 threads + effects/mutex/copy)...");
  const sliceB = {};
  for (const th of [1, 4, 8]) {
    sliceB[`check_${th}t`] = abbaNative(
      `slice_b_check_${th}t`,
      () => runTimedWithRss(TSBLOOD_BIN, ["check", "245", "2000", "1"], { BLOOD_THREADS: String(th) }),
      () => runTimedWithRss(TSRS_BIN, ["check", "245", "2000", "1", String(th)]),
      {
        runs: 7,
        checkParity: (b, r) => {
          if (b.passed !== r.passed || b.failed !== r.failed || b.checksum !== r.checksum || b.steps !== r.steps) {
            throw new Error(`Slice B parity mismatch on ${th}t: blood=${JSON.stringify(b)} rust=${JSON.stringify(r)}`);
          }
        },
      }
    );
  }
  sliceB.blood_effect_noop_1t = benchSingle(
    "blood_effect_noop_1t",
    () => runTimedWithRss(TSBLOOD_BIN, ["check-effect", "245", "2000", "1"], { BLOOD_THREADS: "1" })
  );
  sliceB.blood_effect_noop_4t = benchSingle(
    "blood_effect_noop_4t",
    () => runTimedWithRss(TSBLOOD_BIN, ["check-effect", "245", "2000", "1"], { BLOOD_THREADS: "4" })
  );
  sliceB.blood_effect_stateful_1t = benchSingle(
    "blood_effect_stateful_1t",
    () => runTimedWithRss(TSBLOOD_BIN, ["check-effect-stateful", "245", "2000", "1"], { BLOOD_THREADS: "1" })
  );
  sliceB.blood_effect_stateful_4t = benchSingle(
    "blood_effect_stateful_4t",
    () => runTimedWithRss(TSBLOOD_BIN, ["check-effect-stateful", "245", "2000", "1"], { BLOOD_THREADS: "4" })
  );
  sliceB.shared_mutex_4t = abbaNative(
    "slice_b_shared_mutex_4t",
    () => runTimedWithRss(TSBLOOD_BIN, ["check-mutex", "245", "2000", "1"], { BLOOD_THREADS: "4" }),
    () => runTimedWithRss(TSRS_BIN, ["check-mutex", "245", "2000", "1", "4"]),
    { runs: 5 }
  );
  sliceB.blood_copy_trap_1t = benchSingle(
    "blood_copy_trap_1t",
    () => runTimedWithRss(TSBLOOD_BIN, ["check-copy-trap", "245", "2000", "1"], { BLOOD_THREADS: "1" }),
    5
  );

  console.error("4/6 Running Wasm duel in Node (V8) and Bun (JSC)...");
  const wasmV8 = JSON.parse(runCmd("node", ["bench/wasm_duel.mjs"]).stdout);
  const wasmJsc = JSON.parse(runCmd("bun", ["bench/wasm_duel.mjs"]).stdout);

  console.error("5/6 Measuring incremental check latency (blood check vs cargo check)...");
  const incremental = measureIncrementalCheck();

  console.error("6/6 Measuring tsgo context baseline on corpus...");
  const tsgo = measureTsgoContext();

  const summary = {
    env: envInfo,
    parity: { slice_a_files: parityFiles, slice_a_scan_mismatches: 0, slice_a_parse_mismatches: 0 },
    slice_a: sliceA,
    slice_b: sliceB,
    wasm: { v8: wasmV8, jsc: wasmJsc },
    incremental,
    tsgo_context: tsgo,
  };

  writeFileSync("bench/results/benchmark_summary.json", JSON.stringify(summary, null, 2));
  console.log("Wrote bench/results/benchmark_summary.json");
}

main();

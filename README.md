# tsblood

Empirical benchmark comparing `anomalyco/blood` against `oxc-project/tsrs` (Rust port of TypeScript 7) and `tsgo` across two vertical slices:

- **Slice A (`blood/tsblood/src/{kind,ast,scanner,parser*}.blood`):** TypeScript scanner, flat 28-byte-node AST arena with 32-bit handles, and recursive-descent parser verified against `tsrs_scanner` and `tsrs_parser` on all 245 files (12.27 MB, 256k lines) of `microsoft/TypeScript` v5.8.3 (`src/compiler` and `src/services`).
- **Slice B (`blood/tsblood/src/checker.blood` and `rust/tsrs_driver/src/checker.rs`):** Exact 1:1 matched checker micro-kernel implementing hash-consed type interning, `(TypeId, TypeId)` relation memoization, recursive structural subtyping (objects, contravariant functions, unions, intersections, generics, conditionals, coinductive cycles), and 1/4/8-thread parallel checking over shared immutable arenas, plus Blood typed-effect (`needs`/`fails`), `Shared<Mutex>`, and value-copy probes.
- **WebAssembly (`blood/tsblood_wasm`, `blood/tsblood_check_wasm`, `rust/tsrs_wasm_bench`, `rust/tsrs_check_wasm`):** Freestanding `wasm32-unknown-unknown` modules measured for raw and `gzip -9` size and runtime speed on Node (V8) and Bun (JSC).

See [REPORT.md](REPORT.md) for the full measured results, profiler limiters, friction log, porting economics, and Go/No-Go verdict.

## Prerequisites

- `blood 0.0.25` at `~/.blood/bin/blood`
- `rustc` / `cargo` `1.100.1` with `wasm32-unknown-unknown` target (`rustup target add wasm32-unknown-unknown`)
- LLVM/LLD (`brew install llvm lld`) for Blood WebAssembly linking
- `node` (V8) and `bun` (JSC)
- Local reference checkouts under `.refs/` (gitignored):
  - `.refs/tsrs` (`oxc-project/tsrs`)
  - `.refs/corpus/typescript` (`microsoft/TypeScript` tag `v5.8.3`, sparse checkout of `src/compiler` and `src/services`)
  - `.refs/tsgo` (`@typescript/native-preview`)

## Setup references

```sh
mkdir -p .refs/corpus .refs/tsgo
git clone --depth 1 https://github.com/oxc-project/tsrs.git .refs/tsrs
git clone --depth 1 --filter=blob:none --sparse --branch v5.8.3 https://github.com/microsoft/TypeScript.git .refs/corpus/typescript
git -C .refs/corpus/typescript sparse-checkout set src/compiler src/services
(cd .refs/tsgo && npm init -y && npm install --no-audit --no-fund @typescript/native-preview)
```

## Build and run

```sh
# Build native Blood and Rust binaries
mkdir -p target
~/.blood/bin/blood test
~/.blood/bin/blood build tsblood.main -o target/tsblood --opt 3 --lto thin
(cd rust && cargo build --release)

# Build freestanding Wasm modules (opt 3 and opt z)
BLOOD_CC=/opt/homebrew/opt/llvm/bin/clang BLOOD_WASM_LD=/opt/homebrew/opt/lld/bin/wasm-ld \
  ~/.blood/bin/blood build tsblood_wasm.root -o target/tsblood_opt3.wasm --emit cdylib --target wasm32-unknown-unknown --opt 3
BLOOD_CC=/opt/homebrew/opt/llvm/bin/clang BLOOD_WASM_LD=/opt/homebrew/opt/lld/bin/wasm-ld \
  ~/.blood/bin/blood build tsblood_wasm.root -o target/tsblood_optz.wasm --emit cdylib --target wasm32-unknown-unknown --opt z
BLOOD_CC=/opt/homebrew/opt/llvm/bin/clang BLOOD_WASM_LD=/opt/homebrew/opt/lld/bin/wasm-ld \
  ~/.blood/bin/blood build tsblood_check_wasm.root -o target/tsblood_check_opt3.wasm --emit cdylib --target wasm32-unknown-unknown --opt 3
BLOOD_CC=/opt/homebrew/opt/llvm/bin/clang BLOOD_WASM_LD=/opt/homebrew/opt/lld/bin/wasm-ld \
  ~/.blood/bin/blood build tsblood_check_wasm.root -o target/tsblood_check_optz.wasm --emit cdylib --target wasm32-unknown-unknown --opt z

export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
(cd rust/tsrs_check_wasm && cargo build --release --target wasm32-unknown-unknown)
cp rust/tsrs_check_wasm/target/wasm32-unknown-unknown/release/tsrs_check_wasm.wasm target/tsrs_check_opt3.wasm
(cd rust/tsrs_check_wasm && CARGO_PROFILE_RELEASE_OPT_LEVEL=z cargo build --release --target wasm32-unknown-unknown)
cp rust/tsrs_check_wasm/target/wasm32-unknown-unknown/release/tsrs_check_wasm.wasm target/tsrs_check_optz.wasm
(cd rust/tsrs_wasm_bench && cargo build --release --target wasm32-unknown-unknown)
cp rust/tsrs_wasm_bench/target/wasm32-unknown-unknown/release/tsrs_wasm_bench.wasm target/tsrs_opt3.wasm
(cd rust/tsrs_wasm_bench && CARGO_PROFILE_RELEASE_OPT_LEVEL=z cargo build --release --target wasm32-unknown-unknown)
cp rust/tsrs_wasm_bench/target/wasm32-unknown-unknown/release/tsrs_wasm_bench.wasm target/tsrs_optz.wasm

# Run the full benchmark suite
node bench/run.mjs
```

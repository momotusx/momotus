#!/usr/bin/env bash
# Builds the core (crates/mq-wasm) for the web page build (`vite build --mode page`):
# wasm-bindgen glue for a module Worker, no MVP lowering and no Node glue. The
# webOS core (apps/webos/scripts/build-wasm.sh) is a separate output and target dir.
#   OUT      output dir (default apps/web/page-core, what vite.config.ts reads)
#   TOOLS    wasm-bindgen 0.2.129 and wasm-opt (default .tools/bin, as fetch-tools.sh fills it)
#   LLVM     dir with clang and llvm-ar for SQLite's C half
#   CARGO_TARGET_DIR  default ~/.cargo-targets/marquee-<checkout>-page
set -euo pipefail
cd "$(dirname "$0")/../../.."
root=$(pwd)
OUT="${OUT:-apps/web/page-core}"
TOOLS="${TOOLS:-$root/.tools/bin}"
LLVM="${LLVM:-/opt/homebrew/opt/llvm@20/bin}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cargo-targets/marquee-$(basename "$root")-page}"
for tool in wasm-bindgen wasm-opt; do
  [ -x "$TOOLS/$tool" ] || { echo "no $tool in $TOOLS" >&2; exit 1; }
done

# RUSTFLAGS replaces .cargo/config.toml's, which asks for the TV's pure MVP wasm.
CARGO_INCREMENTAL=0 RUSTFLAGS='--cfg getrandom_backend="wasm_js"' \
  CC_wasm32_unknown_unknown="$LLVM/clang" AR_wasm32_unknown_unknown="$LLVM/llvm-ar" \
  cargo build -j 4 --target wasm32-unknown-unknown -p mq-wasm --profile wasm

rm -rf "${OUT:?}"
"$TOOLS/wasm-bindgen" --target web --out-dir "$OUT" "$CARGO_TARGET_DIR/wasm32-unknown-unknown/wasm/mq_wasm.wasm"
"$TOOLS/wasm-opt" -Oz "$OUT/mq_wasm_bg.wasm" -o "$OUT/mq_wasm_bg.opt.wasm"
mv "$OUT/mq_wasm_bg.opt.wasm" "$OUT/mq_wasm_bg.wasm"
echo "page core size $(wc -c <"$OUT/mq_wasm_bg.wasm" | tr -d ' ')"

#!/bin/sh
# Build the web page into web/dist: the Rust protocol core as WASM, then the Vite page.
# Installs a minimal Rust toolchain and wasm-pack when they are missing (Cloudflare's build image
# has neither), so the same command works locally and in Workers Builds.
set -eu
cd "$(dirname "$0")/.."
WASM_PACK=0.15.1

export PATH="$HOME/.cargo/bin:$PATH"
if ! command -v cargo >/dev/null 2>&1; then
  echo "installing Rust (minimal profile)"
  curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --no-modify-path
fi
rustup target add wasm32-unknown-unknown
if ! command -v wasm-pack >/dev/null 2>&1; then
  echo "installing wasm-pack $WASM_PACK"
  a=$(uname -m)
  curl -sSfL "https://github.com/rustwasm/wasm-pack/releases/download/v$WASM_PACK/wasm-pack-v$WASM_PACK-$a-unknown-linux-musl.tar.gz" \
    | tar -xz --strip-components=1 -C "$HOME/.cargo/bin" "wasm-pack-v$WASM_PACK-$a-unknown-linux-musl/wasm-pack"
fi

cd web
pnpm install --frozen-lockfile
pnpm run wasm
pnpm run build

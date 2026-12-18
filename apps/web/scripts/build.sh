#!/usr/bin/env bash
# Builds the web app into apps/web/dist: the WebAssembly, wasm-bindgen's JavaScript glue, index.html and boot.js.
# Needs the wasm32-unknown-unknown target and wasm-bindgen-cli at the version Cargo.lock pins (README.md).
# Usage: apps/web/scripts/build.sh [--dev]
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
root="$(cd "$here/../.." && pwd)"
profile=web
[[ "${1:-}" == "--dev" ]] && profile=dev
out_dir=$([[ $profile == dev ]] && echo debug || echo web)
target_dir="${CARGO_TARGET_DIR:-$root/target}"

# The version Cargo.lock pins: the line after `name = "wasm-bindgen"`. Plain bash, no awk or sed.
want=""
found=""
while IFS= read -r line; do
  if [[ -n $found ]]; then want=${line#version = \"}; want=${want%\"}; break; fi
  [[ $line == 'name = "wasm-bindgen"' ]] && found=1
done < "$root/Cargo.lock"
have=$(wasm-bindgen --version 2>/dev/null || true)
have=${have#wasm-bindgen }
have=${have%% *}
if [[ "$have" != "$want" ]]; then
  echo "wasm-bindgen-cli $want is needed (found: ${have:-none}): cargo install wasm-bindgen-cli --version $want --locked" >&2
  exit 1
fi

cargo build --locked --profile "$profile" --target wasm32-unknown-unknown -p nexus-web-gpui --manifest-path "$root/Cargo.toml"
rm -rf "$here/dist"
mkdir -p "$here/dist"
# Release builds drop the function-name table (about 10 MB); dev builds keep it for readable panics.
strip_names=()
[[ $profile == web ]] && strip_names=(--remove-name-section --remove-producers-section)
wasm-bindgen --target web --no-typescript --out-dir "$here/dist" --out-name nexus_web "${strip_names[@]}" \
  "$target_dir/wasm32-unknown-unknown/$out_dir/nexus_web_gpui.wasm"
if [[ $profile == web ]] && command -v wasm-opt >/dev/null; then
  wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals \
    "$here/dist/nexus_web_bg.wasm" -o "$here/dist/nexus_web_bg.wasm"
fi
cp "$here/web/index.html" "$here/web/boot.js" "$here/web/vercel.json" "$here/dist/"
size=$(du -h "$here/dist/nexus_web_bg.wasm")
echo "built $here/dist (${size%%[[:space:]]*} of WebAssembly)"

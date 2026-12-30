#!/bin/bash
# Run from the repository root. Use a clean release dependency directory.
set -euo pipefail
deps=$1
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for f in base framebuffer rfb/proto rfb/decode; do
  git show "99128c1:vendor/peephole/src/$f.rs" > "$tmp/${f##*/}.rs"
done
cp vendor/peephole/src/rfb/decode.rs "$tmp/candidate.rs"
cp benchmarks/raw/micro.rs "$tmp/main.rs"
args=()
for crate in anyhow tokio flate2; do
  files=("$deps/lib$crate-"*.rlib)
  [[ ${#files[@]} == 1 && -f ${files[0]} ]] || { echo "Expected one $crate rlib in $deps" >&2; exit 1; }
  args+=(--extern "$crate=${files[0]}")
done
rustc --edition 2024 -C opt-level=3 -C codegen-units=1 -C lto=fat \
  -L "dependency=$deps" "${args[@]}" "$tmp/main.rs" -o "$tmp/micro"
/usr/bin/python3 -B benchmarks/raw/micro.py "$tmp/micro"

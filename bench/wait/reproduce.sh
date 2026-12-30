#!/bin/bash
# Run from this checkout on Apple Silicon with the pinned nightly already available.
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
mkdir -p vendor/peephole/target
out=$(mktemp -d "$root/vendor/peephole/target/wait.XXXXXXXX")
echo "Results in $out"
export CARGO_PROFILE_RELEASE_STRIP=symbols
mkdir "$out/base"
git archive 99128c178f07beb15eeb740ee33db69412e74c47:vendor/peephole | tar -xf - -C "$out/base"
cd vendor/peephole
for side in before after; do
    export CARGO_TARGET_DIR="$out/target-$side"
    source_dir=$out/base
    if [[ $side == after ]]; then source_dir=$PWD; fi
    cargo build --manifest-path "$source_dir/Cargo.toml" --release --target aarch64-apple-darwin --locked -j1
    cp "$CARGO_TARGET_DIR/aarch64-apple-darwin/release/peephole" "$out/$side"
done
cd "$root"
/usr/bin/python3 bench/wait/run.py "$out/before" "$out/after" > "$out/rpc.log"
/usr/bin/python3 bench/wait/summary.py "$out/rpc.log"
cd vendor/peephole
anyhow=$(find "$CARGO_TARGET_DIR/aarch64-apple-darwin/release" -name 'libanyhow-*.rlib' -print -quit)
rustc --edition 2024 -A dead_code -C opt-level=3 -C codegen-units=1 -C lto=fat \
    --extern anyhow="$anyhow" --extern anyhow="${anyhow%.rlib}.rmeta" "$root/bench/wait/probe.rs" -o "$out/probe"
"$out/probe" > "$out/probe.log"
/usr/bin/python3 "$root/bench/wait/summary.py" "$out/probe.log"

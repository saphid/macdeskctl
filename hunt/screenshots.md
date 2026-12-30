# Reusing the last unchanged Peephole screenshot

## Premise and direct test

Resizing and PNG encoding consume over 90% of a warm unchanged UI screenshot through `launch.exchange`. Reusing the last small render should cut that latency by at least 10×.

Before changing the client, I alternated the unmodified binary and a standalone call to its release library's `render` function. Each produced the same 301,832-byte PNG of a synthetic editor window with a sidebar, status bar and rows of coloured glyph-like rectangles. Rendering alone took 13.78 [13.65–14.61] ms against 14.33 [14.27–15.14] ms through MCP, about 96%. For two colour bands the corresponding times were 12.14 [11.90–13.54] and 12.55 [12.18–16.72] ms. These are independent wall times on a busy Mac, so the shares are estimates.

## Method

The view-only client connects to a synthetic loopback RFB server. Each session starts with one raw 3456 × 2234 RGBX frame. Five alternating pairs per case, one call at a time. Times start at writing the MCP tools/call and end at reading the complete response line through the real Python exchange function. Cold includes the RFB connection and first frame after MCP initialization. Warm is the median of the next four calls. Changed measures the next call after a 128 × 128 update has landed, confirmed by the next incremental request. The render probe also discards its first call and takes the median of four. Client-side JSON parsing, image validation and footprint sampling are outside the timer. No login, tunnel, real display, or human input is involved.

The harness checks every response ID, success, decoded PNG bytes and description against the baseline. It also checks sizing, two different regions, a forced same-size reconnect with new pixels and an 800 × 600 DesktopSize update. The two disconnect warnings in this run are deliberate. Rust tests cover reuse by pointer identity, oversized rejection, writes and post-input refresh against a fake server.

## Results

Three runs of five alternating pairs on an 18-core Forgebook, pooled without trimming. The first run omitted footprint, so memory uses ten pairs. Each cell shows median [min–max] in milliseconds or MiB of Rust child physical footprint just after the warm calls. All responses validated with zero errors.

| Scene | Phase | Before | After |
|---|---|---:|---:|
| bands | MiB | 63.094 [62.875–63.282] | 62.688 [62.579–62.797] |
| bands | changed | 22.693 [16.746–29.220] | 22.221 [17.067–29.839] |
| bands | cold | 49.426 [35.993–69.764] | 47.160 [33.340–57.628] |
| bands | warm | 22.119 [17.300–27.855] | 0.321 [0.215–1.309] |
| editor | MiB | 65.290 [65.032–65.454] | 64.829 [64.454–65.282] |
| editor | changed | 26.396 [20.842–126.465] | 28.502 [19.997–47.828] |
| editor | cold | 53.795 [40.402–138.761] | 54.386 [39.961–127.344] |
| editor | warm | 30.147 [20.962–64.957] | 1.624 [1.015–31.634] |
| noise | MiB | 110.376 [108.532–112.844] | 110.712 [109.766–113.219] |
| noise | changed | 47.260 [37.023–108.165] | 51.481 [38.041–94.041] |
| noise | cold | 74.437 [63.209–240.161] | 76.332 [62.658–187.314] |
| noise | warm | 46.235 [37.544–86.642] | 49.256 [39.261–95.719] |

The unchanged editor was 18.6× faster at the pooled median. Host load varied substantially with unrelated builds and local test compilation. One-minute load at the start of the three rounds was 24, about 20 and 89. Editor warm medians by round were 21.879 → 1.102, 30.345 → 1.771 and 38.086 → 2.417 ms. The second round included a 31.634 ms cached sample. In that round a separate render-only repeat took 26.505 [23.634–26.901] ms versus 28.492 [25.054–34.431] ms through the baseline MCP path, again about 93%. Absolute latencies are load-sensitive. The large win applies to repeated eligible calls only. No clear change for first frames, changed pixels or high entropy. Footprint includes allocator effects and does not isolate live cache bytes.

## Bound and limitations

One entry per session, keyed by screen space, optional region and output edge. The framebuffer read lock spans lookup, rendering and publication. Every write clears the entry before mutation, even for an empty update, an unrelated rectangle or a partial decode error. A fresh frame after input therefore misses. The normal ready and freshness checks still run and the warning text is rebuilt each time. A timeout retains the existing warning about potentially old pixels. A hit still pays for base64, JSON and both pipes.

The cache holds at most 512 KiB of PNG capacity plus fixed metadata. That covers this 301,832-byte editor and 25,989-byte bands fixture while excluding the 4,771,298-byte noise PNG. Small results shed the encoder's initial 1,192,464-byte reservation before admission. A previous small entry can remain when a different, oversized request misses. Retained data can live through idle until replacement on reconnect or process exit. Concurrent responses, allocator overhead and temporary render buffers are outside this bound. There is no disk cache. Encountering the same pixels in a new update still triggers rendering. This benchmark says nothing about the proportion of live calls that qualify.

## Reproduce on an Apple Silicon Mac

Both clients used the installed Homebrew rustc 1.97.1, Cargo release settings with symbol stripping and the locked dependencies. The production builder pins nightly-2026-10-23. No toolchain was installed and no deployment was performed. Run from the repository root with a compatible compiler, system Python 3.9+ and a fresh target directory. The render probe uses the baseline library.

```sh
set -eu
export CARGO_PROFILE_RELEASE_STRIP=symbols
export CARGO_TARGET_DIR="$PWD/vendor/peephole/target"
d="$CARGO_TARGET_DIR"
mkdir -p "$d/base"
git archive 82c1689:vendor/peephole | tar -xf - -C "$d/base"
cargo build --release --locked -j2 --target-dir "$d/original" --manifest-path "$d/base/Cargo.toml"
cp "$d/original/release/peephole" "$d/before"
rustc --edition 2024 -O -C lto=fat -C codegen-units=1 -L dependency="$d/original/release/deps" \
  --extern peephole="$d/original/release/libpeephole.rlib" hunt/render.rs -o "$d/render"
/usr/bin/python3 hunt/screenshots.py "$d/before" "$d/render"
cargo build --release --locked -j2 --manifest-path vendor/peephole/Cargo.toml
cp "$d/release/peephole" "$d/after"
/usr/bin/python3 hunt/screenshots.py "$d/before" "$d/after"
cargo test --release --locked -j2 --manifest-path vendor/peephole/Cargo.toml -- --test-threads=1
```

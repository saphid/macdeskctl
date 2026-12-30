# Reusing the last unchanged Peephole screenshot

## Premise and direct test

The original hypothesis was that rendering takes over 90% of a warm editor screenshot and reuse would speed up the call at least 10×. Main changed the bridge to parse and reserialize each response. I retested against `99128c1` with that bridge on both sides. The previous branch's measurements do not carry over.

On the baseline, five alternating pairs of standalone release renders and full warm MCP calls produced identical PNGs. The synthetic editor has a sidebar, status bar and rows of coloured glyph-like rectangles. Rendering took 28.893 [26.652–33.365] ms versus 32.818 [30.998–37.889] ms through MCP, about 88%. For two colour bands, rendering took 21.744 [21.200–22.372] ms versus 22.724 [22.043–24.072] ms, about 96%. These shares are estimates from independent wall times. The editor falls short of the original premise.

## Method

The view-only client connects to a synthetic loopback RFB server. Each session starts with one raw 3456 × 2234 RGBX frame. Five alternating pairs per case, one call at a time. Times start at writing the MCP tools/call and end at reading the complete response line through the current Python `launch.main`, including the worker queue, timeout handling, JSON decoding and reserialization. Only the server factory is replaced with a local view-only child and the host label is fixed for the test. Cold includes the discovery-to-live child switch, replay, RFB connection and first frame after MCP initialization. Warm is the median of the next four calls. Changed measures the next call after a 128 × 128 update has landed, confirmed by the next incremental request. The render probe also discards its first call and takes the median of four. Client-side JSON parsing, image validation and footprint sampling are outside the timer. No login, tunnel, real display, or human input is involved.

The harness checks every response ID, success, decoded PNG bytes and description against the baseline. It also checks sizing, two different regions, a forced same-size reconnect with new pixels and an 800 × 600 DesktopSize update. The two disconnect warnings in this run are deliberate. Rust tests cover reuse by pointer identity, oversized rejection, writes and post-input refresh against a fake server.

## Results

Unchanged editor calls were **9.84× faster** at the median, below the 10× hypothesis. The smaller bands response improved 41.1×. Changed, cold and high-entropy ranges overlap. There is no clear improvement for those cases. The editor's 28.54 ms saving is consistent with the separate render measurement. Even on hits the Python bridge parses and serializes the entire base64 response.

Five alternating pairs against `99128c1` on an 18-core Forgebook, with zero response errors. Median [min–max] in milliseconds, plus Rust child physical footprint in MiB just after warm calls. The one-minute load average went from 20.68 to 17.48 during the comparison, with compilation in the background. The 25.741 ms editor outlier is included. Footprint includes allocator effects, so it cannot isolate cache size.

| Scene | Phase | 99128c1 | Patched |
|---|---|---:|---:|
| editor | cold | 72.231 [61.956–79.901] | 72.809 [65.880–110.294] |
| editor | warm | 31.772 [29.484–35.451] | 3.228 [3.088–25.741] |
| editor | changed | 33.139 [31.811–34.619] | 31.274 [29.110–41.094] |
| editor | MiB | 65.297 [64.625–65.438] | 64.766 [64.329–64.797] |
| bands | cold | 64.927 [59.864–74.180] | 68.862 [61.100–91.081] |
| bands | warm | 28.470 [24.961–30.346] | 0.693 [0.534–0.945] |
| bands | changed | 27.683 [25.243–29.533] | 28.760 [25.694–32.246] |
| bands | MiB | 63.016 [62.907–63.094] | 62.672 [62.579–62.688] |
| noise | cold | 131.041 [122.587–134.482] | 121.814 [114.747–128.256] |
| noise | warm | 81.788 [79.443–82.185] | 81.583 [74.283–98.152] |
| noise | changed | 82.149 [73.459–84.861] | 82.683 [80.006–92.620] |
| noise | MiB | 110.251 [108.157–110.829] | 110.672 [108.188–111.204] |

A preliminary comparison reused the same executable from a shared Cargo target directory and was discarded. The reported binaries were verified distinct and the patched dependency file pointed to the checkout sources. The harness now rejects identical binaries. Use separate Cargo target directories as below.

## Bound and limitations

One entry per session, keyed by screen space, optional region and output edge. The framebuffer read lock spans lookup, rendering and publication. Every write clears the entry before mutation, even for an empty update, an unrelated rectangle or a partial decode error. A fresh frame after input therefore misses. The normal ready and freshness checks still run and the warning text is rebuilt each time. A timeout retains the existing warning about potentially old pixels. A hit still pays for base64, JSON and both pipes.

The cache holds at most 512 KiB of PNG capacity plus fixed metadata. That covers this 301,832-byte editor and 25,989-byte bands fixture while excluding the 4,771,298-byte noise PNG. Small results shed the encoder's initial 1,192,464-byte reservation before admission. A previous small entry can remain when a different, oversized request misses. Disconnect clears the entry and disables publication until a new connection writes the framebuffer. A unit test checks that a late render cannot repopulate a disconnected session. The pre-existing raw framebuffer lifetime is unchanged. Concurrent responses, allocator overhead and temporary render buffers are outside this bound. There is no disk cache. Encountering the same pixels in a new update still triggers rendering. This benchmark says nothing about the proportion of live calls that qualify.

## Reproduce on an Apple Silicon Mac

Both clients used the installed Homebrew rustc 1.97.1, Cargo release settings with symbol stripping and the locked dependencies. The production builder pins nightly-2026-10-23. No toolchain was installed and no deployment was performed. Run from the repository root with a compatible compiler, system Python 3.9+ and a fresh target directory. The render probe uses the baseline library.

```sh
set -eu
export CARGO_PROFILE_RELEASE_STRIP=symbols
export CARGO_TARGET_DIR="$PWD/vendor/peephole/target"
d="$CARGO_TARGET_DIR"
mkdir -p "$d/base"
git archive 99128c1:vendor/peephole | tar -xf - -C "$d/base"
cargo build --release --locked -j1 --target-dir "$d/original" --manifest-path "$d/base/Cargo.toml"
cp "$d/original/release/peephole" "$d/before"
rustc --edition 2024 -O -C lto=fat -C codegen-units=1 -L dependency="$d/original/release/deps" \
  --extern peephole="$d/original/release/libpeephole.rlib" hunt/screenshot_render.rs -o "$d/screenshot_render"
/usr/bin/python3 hunt/screenshots.py "$d/before" "$d/screenshot_render"
cargo build --release --locked -j1 --manifest-path vendor/peephole/Cargo.toml
cp "$d/release/peephole" "$d/after"
/usr/bin/python3 hunt/screenshots.py "$d/before" "$d/after"
cargo test --release --locked -j1 --manifest-path vendor/peephole/Cargo.toml -- --test-threads=1
```

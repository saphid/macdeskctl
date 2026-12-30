# Reusing the last unchanged Peephole screenshot

## Premise and direct test

The original hypothesis was that rendering takes over 90% of a warm editor screenshot and reuse would speed up the call at least 10×. Main changed the bridge to parse and reserialize each response. I retested against `99128c1` with that bridge on both sides. The previous branch's measurements do not carry over.

In a separate run during test compilation, five alternating pairs of standalone baseline renders and warm MCP calls produced identical PNGs. The synthetic editor has a sidebar, status bar and rows of coloured glyph-like rectangles. Rendering took 33.470 [31.887–35.754] ms versus 48.716 [40.940–74.446] ms through MCP, about 69%. Bands took 29.243 [28.206–33.552] ms versus 34.202 [30.341–39.254] ms, about 85%. These shares are estimates from independent wall times under variable load. They miss the original 90% premise. The comparison below measures both complete clients directly under the same conditions.

## Invalidation check

The risk was that a new session writer could bypass the invalidating helper. Before changing the design I extracted the original Frame code at `7146f2f`, cached a black 32 × 32 image and painted one white pixel through `frame.pixels.write()`. A second request returned the old PNG while a direct render changed. This was an injected bypass. Existing callers used the helper.

The pixel lock and cache are now private to the frame module. Repeating the bypass from the session side failed to compile with E0616. Callers cannot supply an unrelated framebuffer to the cache. A synchronized test pauses a real capture while a writer attempts to change one pixel, then checks the next screenshot against an uncached render. A second test disconnects during a render and requires an error, release of the prior PNG and a new shot after replacement. A loopback MCP test waits for idle disconnect, repaints one pixel, then reads it from the reconnected client.

## Method

The view-only client connects to a synthetic loopback RFB server. Each session starts with one raw 3456 × 2234 RGBX frame. Five alternating pairs per case, one call at a time. Times start at writing the MCP tools/call and end at reading the complete response line through the current Python `launch.main`, including the worker queue, timeout handling, JSON decoding and reserialization. Only the server factory is replaced with a local view-only child and the host label is fixed for the test. Cold includes the discovery-to-live child switch, replay, RFB connection and first frame after MCP initialization. Warm is the median of the next four calls. Changed measures the next call after a 128 × 128 update has landed, confirmed by the next incremental request. The render probe also discards its first call and takes the median of four. Client-side JSON parsing, image validation and footprint sampling are outside the timer. No login, tunnel, real display, or human input is involved.

The harness checks every response ID, success, decoded PNG bytes and description against the baseline. It also checks sizing, two different regions, a forced same-size reconnect with new pixels and an 800 × 600 DesktopSize update. The two disconnect warnings in this run are deliberate. Rust tests cover reuse by pointer identity, oversized rejection, writes and post-input refresh against a fake server.

The mixed editor sequence models a caret, selection, deletion, two insertions and a panel opening. Six partial updates alternate with six repeats in bursts of zero to two repeats per update. Each session contributes the arithmetic mean of its twelve call durations. Update delivery and the wait for the server to observe the next incremental request are outside each timer. Every changed shot must differ from its predecessor. Every repeat must match exactly.

## Results

**Mixed editor calls took 44% less time** at the median of session means. Unchanged editor calls were 9.59× faster, below the 10× hypothesis. Bands improved 39.0×. The changed, cold and noise ranges overlap. Even on hits the Python bridge parses and serializes the entire base64 response.

Five alternating pairs against `99128c1` on an 18-core Forgebook, with zero response errors. Median [min–max] in milliseconds, plus Rust child physical footprint in MiB just after warm calls. The one-minute load average went from 16.91 to 17.56 during the comparison, with unrelated builds in the background. Footprint includes allocator effects, so it cannot isolate cache size.

| Scene | Phase | 99128c1 | Patched |
|---|---|---:|---:|
| editor | cold | 55.145 [52.677–58.736] | 55.049 [51.869–56.033] |
| editor | warm | 24.899 [24.866–25.910] | 2.597 [2.469–4.898] |
| editor | changed | 25.158 [24.353–26.438] | 26.158 [25.114–28.042] |
| editor | MiB | 65.235 [64.719–65.813] | 64.594 [64.204–64.922] |
| editor | mixed | 25.244 [24.340–26.106] | 14.145 [13.121–14.825] |
| bands | cold | 53.648 [51.437–59.283] | 54.062 [52.924–54.504] |
| bands | warm | 23.190 [22.489–23.699] | 0.594 [0.551–0.830] |
| bands | changed | 23.901 [20.394–25.262] | 22.964 [22.477–27.243] |
| bands | MiB | 63.016 [62.922–63.282] | 62.750 [62.735–62.860] |
| noise | cold | 100.185 [86.263–110.414] | 93.827 [85.007–105.830] |
| noise | warm | 67.370 [58.210–68.864] | 65.689 [60.013–70.649] |
| noise | changed | 69.443 [61.848–74.388] | 63.662 [57.305–75.076] |
| noise | MiB | 112.907 [110.313–113.219] | 112.094 [108.157–113.297] |

## Bound and limitations

One entry per session, keyed by screen space, optional region and output edge. The framebuffer read lock spans lookup, rendering and publication. Every write clears the entry before mutation, even for an empty update, an unrelated rectangle or a partial decode error. A fresh frame after input therefore misses. The normal ready and freshness checks still run and the warning text is rebuilt each time. A timeout retains the existing warning about potentially old pixels. A hit still pays for base64, JSON and both pipes.

The cache holds at most 512 KiB of PNG capacity plus fixed metadata. That covers this 301,832-byte editor and 25,989-byte bands fixture while excluding the 4,771,298-byte noise PNG. Small results shed the encoder's initial 1,192,464-byte reservation before admission. A previous small entry can remain when a different, oversized request misses. Disconnect clears the entry and rejects publication of in-flight renders. A unit test checks that a late render cannot repopulate a disconnected session. The pre-existing raw framebuffer lifetime is unchanged. Concurrent responses, allocator overhead and temporary render buffers are outside this bound. There is no disk cache. Encountering the same pixels in a new update still triggers rendering. This benchmark says nothing about the proportion of live calls that qualify.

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

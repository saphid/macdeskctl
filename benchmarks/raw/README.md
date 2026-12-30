# Raw RGBX conversion

The release client used **43% less CPU per full Raw update** on synthetic Retina loopback. The paced request interval stayed near 100 ms. Screenshot times overlap and the ZRLE control shows no clear change. Peephole advertises ZRLE first. The fraction of real traffic using Raw is unknown.

## Results

Median [minimum–maximum] in milliseconds over seven pairs, alternating which side went first. A is 99128c1 and B is this change. All 42 loopback sessions completed with 252 updates and 84 matching endpoint screenshots. All 112 micro frames passed. No errors or exclusions.

| 3456×2234 loopback | Client CPU per update | Request interval | First screenshot wall |
| --- | ---: | ---: | ---: |
| Raw A | 14.568 [14.311–15.190] | 101.33 [100.32–101.93] | 33.22 [28.37–42.85] |
| Raw B | 8.355 [7.874–8.861] | 101.16 [99.34–102.71] | 26.76 [21.17–37.76] |
| Fragmented Raw A | 16.169 [14.772–16.810] | 100.88 [100.06–101.78] | 30.79 [27.91–68.18] |
| Fragmented Raw B | 9.882 [8.631–10.189] | 100.60 [100.08–101.36] | 31.97 [22.91–49.23] |
| ZRLE A | 4.560 [4.209–4.966] | 100.28 [98.98–101.21] | 18.62 [17.15–22.63] |
| ZRLE B | 4.539 [4.171–5.436] | 100.21 [99.68–100.31] | 18.58 [14.72–21.18] |

| 1933×1081 in memory | Read CPU | Apply CPU | Total CPU |
| --- | ---: | ---: | ---: |
| Raw A | 3.127 [2.660–3.507] | 0.245 [0.227–0.255] | 3.382 [2.895–3.754] |
| Raw B | 1.278 [1.254–1.352] | 0.256 [0.249–0.387] | 1.532 [1.510–1.738] |
| Fragmented Raw A | 2.797 [2.548–3.593] | 0.493 [0.466–0.520] | 3.309 [3.049–4.060] |
| Fragmented Raw B | 1.348 [1.236–1.922] | 0.511 [0.429–0.600] | 1.828 [1.733–2.467] |

The saving comes from reading and converting RGBX. At 8.36 MB in 1.278 ms the new in-memory read processes about 6.5 GB/s. Scaling baseline read plus apply by pixel count gives roughly 12.5 ms, about 86% of full Raw loopback CPU. That is an estimate across fixtures. The same scaling predicts 6.8 ms saved versus 6.2 ms observed. Socket reads, painting and scheduling remain. The writer enforces a 100 ms minimum interval, so Raw transfers averaged about 305 MB/s over loopback. The synthetic server used 3.39–6.34 ms CPU per Raw update. No network, power or live desktop conclusions follow.

Measurements used Apple Silicon, Homebrew rustc 1.97.1, release settings with fat LTO and one codegen unit, and an existing locked baseline build. The deployment builder uses pinned nightly instead. Load average was 18.8 on 18 logical cores before loopback, with other Python and Rust jobs active. A separate baseline-only pilot also showed the pacing floor.

## Reproduce

Run from the repository root on an Apple Silicon Mac with the locked dependencies available. Use a fresh target to keep the release rlibs separate from test variants. The probes use macOS process CPU counters and synthetic data only.

```sh
set -eu
d=$(mktemp -d)
mkdir "$d/base"
git archive 99128c1:vendor/peephole | tar -xf - -C "$d/base"
export CARGO_PROFILE_RELEASE_STRIP=symbols CARGO_TARGET_DIR="$d/target"
cargo build --locked --offline --release -j1 --manifest-path "$d/base/Cargo.toml"
cp "$d/target/release/peephole" "$d/A"
cargo build --locked --offline --release -j1 --manifest-path vendor/peephole/Cargo.toml
cp "$d/target/release/peephole" "$d/B"
bash benchmarks/raw/micro.sh "$d/target/release/deps" > "$d/micro.csv"
/usr/bin/python3 -B benchmarks/raw/loop.py "$d/A" "$d/B" > "$d/loop.csv"
```

## Method

The pre-edit prediction was at least 25% less read plus apply CPU for both Raw layouts. An isolated row conversion on 99128c1 passed in seven alternating pairs on 1933×1081 synthetic frames with mixed tile content. Medians fell from 3.687 to 1.385 ms for one rectangle and 3.540 to 1.733 ms for 527. The tables below use the final sources and independent fixtures.

* **Micro** compares the two decoders in one optimized process. The parent samples child CPU at pipe barriers around read and apply. Both sides pay for the barriers. One warm frame precedes three timed changes. Each frame must consume every byte, match every RGB pixel and return the ordered damage list without resizing. The 64-pixel grid ends in a 13-pixel column and a 57-pixel row. Each frame carries 8,358,292 bytes of RGBX before headers.
* **Loopback** starts a fresh view-only release MCP client for each run. The first screenshot includes connection setup, the initial update, full-size PNG rendering, pipe transfer and JSON parsing. Five subsequent alternating 3456×2234 updates measure steady client CPU and wall time from sending through the next incremental request. The server precomputes the packets and records its own send-loop CPU. Each Raw payload is 30,882,816 bytes before headers. The fragmented case uses 980 rectangles with 127-pixel columns and a short right edge. The ZRLE control sends the same solid tiles on one persistent zlib stream. Both endpoint PNGs must have native dimensions, differ from each other and match baseline hashes across runs and encodings. Each run checks negotiation, update requests, MCP responses and clean exit.

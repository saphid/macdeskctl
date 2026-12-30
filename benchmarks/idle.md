# Peephole after idle disconnect on macOS

## Premise and control

The initial prediction was that dropping the previous RGB frame on idle close would save about 22 MiB per disconnected daemon. Reconnect already creates a fresh black frame and requests a full update before reporting connected. A failed handshake still needs the previous dimensions for `screen_info`.

That prediction failed a control before the change. I allocated two 3456 × 2234 × 3 byte vectors in a standalone Rust process, touched both, dropped one and then the other, and sampled physical footprint and `vmmap` after each drop. Both samples were 45.53 MiB. One live and one empty large allocation became two empty allocations. macOS can keep those pages charged, even compressed. This is why a test that only checks an empty vector misses the problem.

The revised prediction was that releasing **both** the desktop and decoder storage through anonymous mappings would remove about 44 MiB of idle footprint. The principal limit is two RGB buffers at 22.09 MiB each, plus the runtime and smaller allocations that remain. The decoder still needs independent scratch space so tools never see a partially received update. The decoder and framebuffer use the safe anonymous API of locked `memmap2` for buffers at least 1 MiB, with a heap fallback on mapping failure. The fallback preserves behavior but can lose the footprint benefit.

## Reproduce

On Apple Silicon with Git, Xcode tools, rustup and the dated nightly in the vendored toolchain file, from the repository root, run

```sh
set -eu
d=$(mktemp -d)
mkdir "$d/before" "$d/after"
git archive 99128c178f07beb15eeb740ee33db69412e74c47:vendor/peephole | tar xf - -C "$d/before"
git archive HEAD:vendor/peephole | tar xf - -C "$d/after"
export CARGO_BUILD_JOBS=1 CARGO_PROFILE_RELEASE_STRIP=symbols CARGO_TARGET_DIR="$d/target"
for side in before after; do
  (cd "$d/$side" && cargo build --locked --release --target aarch64-apple-darwin)
  cp "$d/target/aarch64-apple-darwin/release/peephole" "$d/$side-bin"
done
(cd "$d/after" && cargo test --locked -- --test-threads=1)
for flag in --profile --exercise '' --zrle; do
  /usr/bin/python3 benchmarks/idle.py "$d/before-bin" "$d/after-bin" $flag
done
/usr/bin/python3 benchmarks/idle.py "$d/before-bin" "$d/after-bin" --zrle --exercise
```

The harness starts a fresh daemon with an empty environment for each observation. Only the disconnect timer changes to one second. A loopback RFB fixture verifies the full non-incremental request on each connection, sends synthetic pixels and observes EOF. The first three columns are Darwin `ri_phys_footprint` in MiB after MCP initialization, after connected `screen_info`, and 100 ms after EOF. The fourth column times MCP screenshot request through response including reconnect, transport, decode, resize and PNG encoding. The fifth column samples footprint again 100 ms after the second EOF, including any allocator retention from a default screenshot. PNG validation, including the expected first RGB pixel of the second desktop and byte equality with the first baseline PNG for that encoding, happens outside the timer. Each run checks the second connected report and process exit. Any failed assertion aborts the run.

The separate profile takes an idle `vmmap` summary. The exercise checks both colours, holds the second frame for 1.25 seconds to cross the idle deadline during a screenshot, then offers an unsupported security type on a third connection and checks the stopped report retains the last geometry and input status. No login or real desktop is involved.

## Verification against main at `99128c1`

The candidate uses vendored tree `3257f574f6b75e68edc49454f69446abdd850d5a`, pinned in `peephole/compile`. The same locked build recipe applies to each tree. The launcher, routing and packaging checks are separate from the daemon benchmark. Run them without a live desktop by pointing discovery at the candidate in an empty temporary home.

```sh
mkdir -p "$d/home/.local/share/peephole"
ln -s "$d/after-bin" "$d/home/.local/share/peephole/peephole"
HOME="$d/home" /usr/bin/python3 -m unittest discover -v -s tests
```

The framebuffer test checks that idle release leaves no addressable pixels, even after repeated release, and that a different desktop replaces the reported dimensions. The session test checks the live slice after server-observed close and the freshly painted region on reconnect. The mock input test breaks a gesture across a reconnect and checks that the old input never reaches the second socket. The launcher tests cover cancellation, tunnel recovery and discovery, including a missing configuration.

### Idle boundary and allocation controls

I tested whether one ordinary close could invalidate the same frame twice. In a scratch copy of `1e4c506`, logging width and height at entry to `Framebuffer::release_pixels` showed 64×48 then 0×0 in the idle reconnect test. Dropping the peer before idle instead gave one 64×48 release during backoff. Removing either path outright would leave a gap. With the shared transition, each test logged one 64×48 release. The activity lock orders tool arrival against publishing Idle. It is dropped before waiting for the framebuffer write lock.

I also tested whether a failed anonymous allocation preserves the decoder’s initialized prefix. A standalone copy of the storage module with a failing mapper exercised construction, growth and clone on the heap. The committed test injects a mapping error without changing the process allocator. It checks zero initialization, cloning and growth from the fallback, including that bytes outside the used prefix are discarded. A mapping failure can still cost memory, and this assumes the ordinary heap allocation succeeds.

The boundary test paints a marker outside the video rectangle before every request. Only a new connection gets the new marker. Calls land around a 30 ms timeout, with a server-observed close every fourth call. The assertion uses the serving connection and decoded pixels, so it accepts either valid scheduling order. Repeat the test with

```sh
(cd "$d/after" && for i in {1..10}; do
  cargo test --locked --test e2e at_idle_deadlines || exit 1
done)
```

## Results on 30 December 2026

Idle footprint after Raw screen_info fell by 44.28 MiB. After a default screenshot the reduction was 44.41 MiB, with additional heap storage retained from image processing. A separate Raw profile showed 22.1 MiB live and 22.1 MiB empty in Malloc Large after baseline disconnect. Neither row remained after the change.

Reconnect timing is inconclusive. The Raw median decreased 6.08 ms and the ZRLE median increased 5.89 ms. Both comparisons had overlapping ranges. A two-sided exact rank-sum test on the recorded times gave p = 0.315 for each encoding (candidate rank sums 91 and 119 out of 210). That does not establish equivalent speed. Mapping and faulting new pages can cost time. ZRLE grows its scratch arena in stages. The larger memory differences include allocator retention across growth and reconnects and depend on the tile mix.

Apple Silicon, 18 logical cores, pinned nightly 2026-10-23, sequential locked release builds with one Cargo job. One-minute load was 20.95 at the start with other Python and Rust workloads active. Ten alternating pairs per encoding, median (minimum–maximum). All 40 measured reconnects returned the changed colour and a byte-identical PNG to the baseline for that encoding, with zero failed runs. The delayed frame and failed reconnect exercise passed for both encodings. All 99 Rust and 14 Bookscreen tests passed. Ten runs of the deadline test checked 400 screenshots in total. The measurements cover the daemon alone on synthetic 3456 × 2234 frames and exclude the launcher, remote network, authentication and SSH.

| Raw | 99128c1 | Candidate |
| --- | --- | --- |
| Before connection, MiB | 2.49 (2.38–2.50) | 2.46 (2.41–2.52) |
| Connected, MiB | 47.30 (47.23–47.42) | 47.24 (47.17–47.30) |
| Idle after screen_info, MiB | 47.37 (47.28–47.42) | 3.09 (3.03–3.16) |
| Reconnect to screenshot, ms | 55.53 (33.99–83.44) | 49.45 (31.21–102.10) |
| Idle after screenshot, MiB | 62.81 (62.64–62.92) | 18.40 (18.28–18.63) |

| ZRLE | 99128c1 | Candidate |
| --- | --- | --- |
| Before connection, MiB | 2.46 (2.42–2.56) | 2.48 (2.41–2.52) |
| Connected, MiB | 59.03 (58.94–59.08) | 47.08 (47.03–47.13) |
| Idle after screen_info, MiB | 59.07 (58.97–59.11) | 2.91 (2.84–2.94) |
| Reconnect to screenshot, ms | 45.20 (39.03–63.11) | 51.09 (39.82–81.09) |
| Idle after screenshot, MiB | 107.22 (105.97–108.30) | 18.13 (18.06–18.27) |

### Observations in execution order

```text
encoding build initial_MiB connected_MiB idle_MiB reconnect_ms idle_after_shot_MiB
Raw 99128c1 2.38 47.23 47.33 34.07 62.81
Raw candidate 2.41 47.19 3.06 31.21 18.44
Raw 99128c1 2.47 47.3 47.33 59.86 62.92
Raw candidate 2.47 47.3 3.14 35.44 18.5
Raw 99128c1 2.5 47.33 47.36 33.99 62.77
Raw candidate 2.45 47.22 3.09 38.06 18.63
Raw 99128c1 2.5 47.42 47.42 35.93 62.64
Raw candidate 2.42 47.19 3.06 50.55 18.28
Raw 99128c1 2.48 47.3 47.39 55.84 62.88
Raw candidate 2.52 47.22 3.03 52.92 18.47
Raw 99128c1 2.5 47.28 47.31 55.22 62.83
Raw candidate 2.41 47.27 3.08 102.1 18.31
Raw 99128c1 2.48 47.31 47.41 50.32 62.69
Raw candidate 2.42 47.17 3.05 49.64 18.3
Raw 99128c1 2.5 47.34 47.38 61.87 62.81
Raw candidate 2.52 47.3 3.11 53.77 18.31
Raw 99128c1 2.45 47.25 47.28 83.44 62.7
Raw candidate 2.5 47.27 3.16 49.25 18.36
Raw 99128c1 2.5 47.28 47.38 57.6 62.88
Raw candidate 2.48 47.28 3.11 49.12 18.48
ZRLE 99128c1 2.42 58.94 58.97 63.11 105.97
ZRLE candidate 2.52 47.13 2.94 54.0 18.13
ZRLE 99128c1 2.55 59.08 59.11 56.96 106.06
ZRLE candidate 2.45 47.13 2.92 52.38 18.11
ZRLE 99128c1 2.53 59.02 59.11 46.59 108.17
ZRLE candidate 2.52 47.13 2.92 59.42 18.11
ZRLE 99128c1 2.45 59.03 59.06 46.5 106.28
ZRLE candidate 2.5 47.03 2.91 81.09 18.23
ZRLE 99128c1 2.56 59.06 59.09 43.91 106.08
ZRLE candidate 2.48 47.05 2.91 52.77 18.13
ZRLE 99128c1 2.47 59.05 59.11 39.57 108.11
ZRLE candidate 2.48 47.09 2.89 46.27 18.06
ZRLE 99128c1 2.5 59.02 59.05 41.84 108.13
ZRLE candidate 2.45 47.03 2.89 41.37 18.27
ZRLE 99128c1 2.45 59.05 59.08 43.49 106.33
ZRLE candidate 2.47 47.06 2.94 49.81 18.2
ZRLE 99128c1 2.44 59.03 59.06 39.03 108.17
ZRLE candidate 2.48 47.09 2.89 43.79 18.19
ZRLE 99128c1 2.45 58.94 59.03 48.7 108.3
ZRLE candidate 2.41 47.05 2.84 39.82 18.11
```

# Peephole after idle disconnect on macOS

## Premise and control

The initial prediction was that dropping the previous RGB frame on idle close would save about 22 MiB per disconnected daemon. Reconnect already creates a fresh black frame and requests a full update before reporting connected. A failed handshake still needs the previous dimensions for `screen_info`.

That prediction failed a control before the change. I allocated two 3456 × 2234 × 3 byte vectors in a standalone Rust process, touched both, dropped one and then the other, and sampled physical footprint and `vmmap` after each drop. Both samples were 45.53 MiB. One live and one empty large allocation became two empty allocations. macOS can keep those pages charged, even compressed. This is why a test that only checks an empty vector misses the problem.

The revised prediction was that releasing **both** the desktop and decoder storage through anonymous mappings would remove about 44 MiB of idle footprint. The principal limit is two RGB buffers at 22.09 MiB each, plus the runtime and smaller allocations that remain. The decoder still needs independent scratch space so tools never see a partially received update. The patch uses the safe anonymous API of locked `memmap2` for buffers at least 1 MiB, with a heap fallback on mapping failure. The fallback preserves behavior but can lose the footprint benefit.

## Reproduce

On Apple Silicon with Git, Xcode tools, rustup and the dated nightly in the vendored toolchain file, from the repository root, run

```sh
set -eu
d=$(mktemp -d)
mkdir "$d/before" "$d/after"
git archive HEAD:vendor/peephole | tar xf - -C "$d/before"
peephole/compile --archive | tar xf - -C "$d/after"
export CARGO_BUILD_JOBS=2 CARGO_PROFILE_RELEASE_STRIP=symbols CARGO_TARGET_DIR="$d/target"
for side in before after; do
  (cd "$d/$side" && cargo build --locked --release --target aarch64-apple-darwin)
  cp "$d/target/aarch64-apple-darwin/release/peephole" "$d/$side-bin"
done
(cd "$d/after" && cargo test --locked -- --test-threads=2)
for flag in --profile --exercise '' --zrle; do
  /usr/bin/python3 benchmarks/idle.py "$d/before-bin" "$d/after-bin" $flag
done
```

The harness starts a fresh daemon with an empty environment for each observation. Only the disconnect timer changes to one second. A loopback RFB fixture verifies the full non-incremental request on each connection, sends synthetic pixels and observes EOF. The first three columns are Darwin `ri_phys_footprint` in MiB after MCP initialization, after connected `screen_info`, and 100 ms after EOF. The fifth samples footprint again 100 ms after the second EOF, including any allocator retention from a default screenshot. The fourth column times MCP screenshot request through response including reconnect, transport, decode, resize and PNG encoding. PNG validation, including the expected first RGB pixel of the second desktop, happens outside the timer. Each run checks the second connected report and process exit. Any failed assertion aborts the run.

The separate profile takes an idle `vmmap` summary. The exercise checks both colours, holds the second frame for 1.25 seconds to cross the idle deadline during a screenshot, then offers an unsupported security type on a third connection and checks the stopped report retains the last geometry and input status. No login or real desktop is involved.

## Results on 30 December 2026

Apple Silicon, 18 logical cores, pinned nightly 2026-10-23, locked release builds, five alternating pairs per encoding. Other builds and Python workloads were active (one-minute load 25.5 at the start). The comparison is for the daemon alone on synthetic 3456 × 2234 frames. It excludes the launcher, remote network, authentication and SSH. Reconnect timing is inconclusive under this load. Reallocating and faulting pages on reconnect can cost time.

The separate Raw profile showed 22.1 MiB live and 22.1 MiB empty in Malloc Large after baseline disconnect. Neither row remained in the patched daemon. The idle session test separately asserts the live pixel slice is empty before reconnect. Memory after a screenshot remains higher because screenshot processing also uses heap buffers. Active memory is not the target.

Each cell below shows median (minimum–maximum). All measured reconnects returned the changed colour, with zero failed runs.

| Raw | Upstream | Patched |
| --- | --- | --- |
| Before connection, MiB | 2.48 (2.42–2.55) | 2.39 (2.34–2.44) |
| Connected, MiB | 47.30 (47.28–47.31) | 47.22 (47.22–47.27) |
| Idle after screen_info, MiB | 47.33 (47.31–47.34) | 3.03 (3.03–3.08) |
| Reconnect to screenshot, ms | 69.44 (54.74–202.96) | 83.39 (38.65–96.83) |
| Idle after screenshot, MiB | 62.83 (62.67–62.89) | 18.47 (18.31–18.67) |

| ZRLE with compressible raw tiles | Upstream | Patched |
| --- | --- | --- |
| Before connection, MiB | 2.42 (2.41–2.53) | 2.42 (2.41–2.45) |
| Connected, MiB | 58.97 (58.97–59.00) | 47.05 (47.02–47.11) |
| Idle after screen_info, MiB | 59.00 (59.00–59.03) | 2.86 (2.83–2.94) |
| Reconnect to screenshot, ms | 98.78 (67.95–151.89) | 65.26 (53.62–97.11) |
| Idle after screenshot, MiB | 108.02 (106.17–108.22) | 18.17 (18.17–18.30) |

ZRLE grows its scratch arena in stages. The larger deltas include allocator retention across growth and reconnects. They should not be extrapolated to arbitrary tile mixes or actual remote desktops.

### Observations in execution order

```text
encoding build  initial_MiB connected_MiB idle_MiB reconnect_ms idle_after_shot_MiB
Raw baseline 2.42 47.31 47.34 54.74 62.67
Raw final 2.39 47.22 3.03 38.65 18.67
Raw baseline 2.45 47.28 47.31 69.44 62.89
Raw final 2.44 47.25 3.06 57.88 18.31
Raw baseline 2.48 47.3 47.33 101.24 62.89
Raw final 2.39 47.22 3.03 83.39 18.63
Raw baseline 2.52 47.3 47.33 202.96 62.78
Raw final 2.34 47.22 3.03 96.83 18.36
Raw baseline 2.55 47.28 47.31 56.79 62.83
Raw final 2.44 47.27 3.08 83.86 18.47
ZRLE baseline 2.41 59.0 59.03 98.78 108.22
ZRLE final 2.41 47.11 2.91 67.3 18.17
ZRLE baseline 2.53 58.97 59.0 130.5 108.11
ZRLE final 2.45 47.05 2.86 97.11 18.3
ZRLE baseline 2.48 58.98 59.02 72.66 106.25
ZRLE final 2.41 47.02 2.83 60.93 18.2
ZRLE baseline 2.42 58.97 59.0 67.95 106.17
ZRLE final 2.44 47.05 2.84 53.62 18.17
ZRLE baseline 2.41 58.97 59.0 151.89 108.02
ZRLE final 2.42 47.11 2.94 65.26 18.17
```

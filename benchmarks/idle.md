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
```

The harness starts a fresh daemon with an empty environment for each observation. Only the disconnect timer changes to one second. A loopback RFB fixture verifies the full non-incremental request on each connection, sends synthetic pixels and observes EOF. The first three columns are Darwin `ri_phys_footprint` in MiB after MCP initialization, after connected `screen_info`, and 100 ms after EOF. The fourth column times MCP screenshot request through response including reconnect, transport, decode, resize and PNG encoding. The fifth column samples footprint again 100 ms after the second EOF, including any allocator retention from a default screenshot. PNG validation, including the expected first RGB pixel of the second desktop, happens outside the timer. Each run checks the second connected report and process exit. Any failed assertion aborts the run.

The separate profile takes an idle `vmmap` summary. The exercise checks both colours, holds the second frame for 1.25 seconds to cross the idle deadline during a screenshot, then offers an unsupported security type on a third connection and checks the stopped report retains the last geometry and input status. No login or real desktop is involved.

## Verification against main at `99128c1`

The candidate uses vendored tree `cf8a5895d2ca84628cba56e8d609cfae57fa39d8`, pinned in `peephole/compile`. The same locked build recipe applies to each tree. The launcher, routing and packaging checks are separate from the daemon benchmark. Run them without a live desktop by pointing discovery at the candidate in an empty temporary home.

```sh
mkdir -p "$d/home/.local/share/peephole"
ln -s "$d/after-bin" "$d/home/.local/share/peephole/peephole"
HOME="$d/home" /usr/bin/python3 -m unittest discover -v -s tests
```

The framebuffer test checks that idle release leaves no addressable pixels, even after repeated release, and that a different desktop replaces the reported dimensions. The session test checks the live slice after server-observed close and the freshly painted region on reconnect. The mock input test breaks a gesture across a reconnect and checks that the old input never reaches the second socket. The launcher tests cover cancellation, tunnel recovery and discovery, including a missing configuration.

## Results on 30 December 2026

Idle footprint after Raw screen_info fell by 44.20 MiB. After a default screenshot the reduction was 44.25 MiB, with additional heap storage retained from image processing. A separate Raw profile showed 22.1 MiB live and 22.1 MiB empty in Malloc Large after baseline disconnect. Neither row remained after the change.

Both reconnect medians increased. The ranges overlap, so the timing result is inconclusive. Reallocating and faulting pages on reconnect can cost time. ZRLE grows its scratch arena in stages. The larger memory differences include allocator retention across growth and reconnects and depend on the tile mix.

Apple Silicon, 18 logical cores, pinned nightly 2026-10-23, sequential locked release builds with one Cargo job. One-minute load was 10.91 at the start with Python and Swift workloads active. Five alternating pairs per encoding, median (minimum–maximum). All 20 measured reconnects returned the changed colour, with zero failed runs. The delayed frame and failed reconnect exercise passed, as did 96 Rust and 14 Bookscreen tests. The measurements cover the daemon alone on synthetic 3456 × 2234 frames and exclude the launcher, remote network, authentication and SSH.

| Raw | 99128c1 | Candidate |
| --- | --- | --- |
| Before connection, MiB | 2.39 (2.38–2.45) | 2.41 (2.36–2.48) |
| Connected, MiB | 47.23 (47.20–47.27) | 47.23 (47.20–47.31) |
| Idle after screen_info, MiB | 47.28 (47.23–47.33) | 3.08 (3.03–3.14) |
| Reconnect to screenshot, ms | 56.28 (50.84–104.03) | 63.74 (39.97–79.90) |
| Idle after screenshot, MiB | 62.61 (62.50–62.66) | 18.36 (18.23–18.63) |

| ZRLE | 99128c1 | Candidate |
| --- | --- | --- |
| Before connection, MiB | 2.41 (2.39–2.52) | 2.45 (2.41–2.52) |
| Connected, MiB | 58.92 (58.88–59.06) | 47.13 (47.09–47.16) |
| Idle after screen_info, MiB | 58.97 (58.94–59.09) | 2.95 (2.91–2.97) |
| Reconnect to screenshot, ms | 39.77 (38.65–41.55) | 42.20 (36.73–43.17) |
| Idle after screenshot, MiB | 106.39 (105.86–108.22) | 18.17 (18.06–18.27) |

### Observations in execution order

```text
encoding build initial_MiB connected_MiB idle_MiB reconnect_ms idle_after_shot_MiB
Raw 99128c1 2.42 47.23 47.33 52.69 62.53
Raw candidate 2.48 47.22 3.11 54.62 18.47
Raw 99128c1 2.45 47.27 47.3 61.57 62.63
Raw candidate 2.36 47.23 3.08 63.74 18.23
Raw 99128c1 2.39 47.25 47.28 56.28 62.5
Raw candidate 2.41 47.23 3.05 79.9 18.36
Raw 99128c1 2.39 47.2 47.23 50.84 62.66
Raw candidate 2.44 47.2 3.03 73.37 18.31
Raw 99128c1 2.38 47.22 47.25 104.03 62.61
Raw candidate 2.36 47.31 3.14 39.97 18.63
ZRLE 99128c1 2.48 58.97 59.06 41.45 106.39
ZRLE candidate 2.44 47.11 2.91 42.46 18.27
ZRLE 99128c1 2.41 58.92 58.95 39.77 108.22
ZRLE candidate 2.52 47.14 2.95 43.17 18.23
ZRLE 99128c1 2.41 58.88 58.97 38.65 108.06
ZRLE candidate 2.41 47.13 2.97 41.49 18.17
ZRLE 99128c1 2.39 58.91 58.94 39.03 105.86
ZRLE candidate 2.5 47.09 2.97 42.2 18.06
ZRLE 99128c1 2.52 59.06 59.09 41.55 106.14
ZRLE candidate 2.45 47.16 2.95 36.73 18.13
```

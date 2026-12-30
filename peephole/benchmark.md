Premise under test: starting Python for every client dominates discovery even though
the pinned release can answer the entire discovery sequence by itself. Expect a
single native launcher to cut median fresh-process discovery time by at least 10x
and reduce idle resident memory, shifting Python startup to first use.

## Premise test before editing the launcher

Before the main-branch sync, five alternating starts on Forgebook returned equal JSON by ID for initialize,
initialized notification, tools/list (all nine definitions) and ping. The installed
wrapper took 250, 229, 313, 511 and 347 ms versus 8, 20, 55, 11 and 13 ms for
the installed credential-free release alone. This ruled out schema generation as
the main cost. The direct binary is a diagnostic control, not a usable replacement
for the launcher. An intermediate version retaining the shell entry point measured
111.93 vs 20.53 ms median under load. The native executable now owns the CLI too.

## Staged launcher results

Fresh-process discovery was **16.1× faster** on Forgebook. The first launch after
copying the executables was 9.8× faster. The first tool call now pays for Python.
The combined wait through a synthetic success fell by 12.81 ms in the separate
success series. Total time through a missing-config error was inconclusive.

Medians with min–max, 30 December 2026. Seven alternating pairs per timing,
five pairs of eight concurrent clients for memory. Each pair used new empty homes.
The first launch starts without local Python bytecode. The second starts new
processes from those same installs. Neither purges the OS disk cache.

| Measurement | 99128c1 | Native |
|---|---:|---:|
| First discovery after staging, ms | 384.71 (323.94–507.97) | 39.16 (32.97–55.71) |
| First call after staging, ms | 2.16 (1.61–2.33) | 338.19 (275.19–401.29) |
| Staging launch through error, ms | 386.88 (326.12–510.30) | 377.34 (310.67–457.00) |
| Fresh process discovery, ms | 106.36 (97.01–141.16) | 6.60 (5.96–14.86) |
| First call in fresh process, ms | 2.19 (1.70–3.36) | 89.54 (71.89–159.61) |
| Fresh launch through error, ms | 108.26 (99.20–144.52) | 95.79 (78.97–166.21) |
| Success series discovery, ms | 81.79 (78.69–84.26) | 5.54 (4.66–5.80) |
| Synthetic successful call, ms | 7.85 (7.14–9.02) | 71.03 (69.11–77.50) |
| Fresh launch through success, ms | 89.64 (85.83–93.28) | 76.83 (74.61–83.26) |
| Sum of idle RSS, MiB | 161.83 (161.50–161.98) | 18.88 (18.75–18.95) |
| Sum of macOS physical footprint, MiB | 105.24 (104.93–105.43) | 12.13 (12.00–12.21) |
| Idle processes | 16 | 8 |

Discovery starts before spawning the registered command and ends after parsing
and comparing every response by ID against the real release plus the target
prefix. The error series stops at missing configuration. The success series
warms each staged copy once, then alternates seven new processes per side.
Both temporary bridge copies start a new credential-free release, replay the
handshake and replace the screen_info operation with ping. They return a
synthetic result only after a successful reply. This excludes authentication,
SSH, VNC and screen work. Compare paired sides within each series.

All 124 discoveries matched. Including warmups, the harness verified 28 expected
errors, 16 synthetic successes and 44 subsequent lists with zero unexpected
failures. Memory includes each launcher and its children 200 ms after discovery.
RSS can count shared pages repeatedly. Physical footprint uses Darwin
proc_pid_rusage v0. No fleet-wide savings are extrapolated.

The 18-core host had concurrent workloads (one-minute load 15.48 at start).
Separate getrusage checks through EOF measured 80.2–80.7 ms of child CPU on
main and 3.3–3.7 ms with native discovery. Python -X importtime attributed 52 ms
to importing launch, including hostname lookup. Deferring Python and child
startup moves most of that work to the first call. The serial harness used
1.7–2.0 ms of CPU per discovery in the CPU check.

## Reproduce

On a Book with the matching installed Peephole release, from the repository root
with 99128c1 available locally, run

```sh
cargo build --manifest-path peephole/discovery/Cargo.toml --release --locked -j1
/usr/bin/python3 -m unittest discover -s tests
/usr/bin/python3 tests/benchmark_discovery.py
```

The harness stages both entry points without installing them. Only the release
binary is reused (arm64 SHA-256
`fd82b1799135bd7d8733b15933350e55302986277afadf860ffe3f73eba60a40`). The local shim used arm64 Rust 1.97.1 with the committed lock.
The fleet installer uses the upstream dated nightly for both architectures.
The fleet build, deployment and live connections were outside this experiment.

## Follow-up premises before hardening

1. A bounded prefix plus partial-frame continuation can transfer every pipelined
   request without a fork if a fresh nonblocking macOS pipe accepts that prefix.
2. The fast path can advertise stale tools after a snapshot edit or accept
   malformed nested initialize fields that the real server rejects.
3. The synthetic successful first call should mostly move bridge startup from
   discovery into the call. Compare both phases and the combined wait.
4. The interpreter site hook might add material first-use time. Compare the
   standard-library bridge import with and without site before considering flags.

A nonblocking write to an empty pipe accepted 12 KiB in full on this host.
The launcher now caps the prefix at 8 KiB plus at most 4 KiB of read-ahead.
It closes the writer before exec and Python completes any split frame from
stdin. Tests cover both sides of the cutoff, a 200 KB frame, cancellation,
disconnect and overlapping clients with distinct payloads.

Before hardening, a renamed tool in a modified snapshot was advertised and
invalid roots or client title fields returned success instead of main's -32602.
The launcher now compares the snapshot digest with the installed manifest
and delegates missing, changed or unsupported cases to the existing bridge.
This detects accidental drift. The local manifest is not a trust boundary.

Seven alternating bridge imports with and without Python site initialization
had overlapping ranges (235–532 and 225–339 ms under changing load). Leave
Python's startup flags intact. The successful call still pays for the bridge.

The arm64 suite passed 26 tests. The 11 launcher integration tests also passed
with the x86_64 launcher under Rosetta and the same arm64 runtime. Cross-build
used the local Rust 1.97.1 standard library sources with Cargo build-std, one
job and a worktree-local Cargo home. Native Intel hardware and the production
dual-architecture build recipe remain untested.

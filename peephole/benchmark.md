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

Fresh-process discovery was **13.4× faster** on Forgebook. The first launch after
copying the executables was 8.2× faster. The first tool call now pays for Python.
The overlapping total ranges give no clear speedup through first use.

Medians with min–max, 30 December 2026. Seven alternating pairs per timing,
five pairs of eight concurrent clients for memory. Each pair used new empty homes.
The first launch starts without local Python bytecode. The second starts new
processes from those same installs. Neither purges the OS disk cache.

| Measurement | 99128c1 | Native |
|---|---:|---:|
| First discovery after staging, ms | 416.59 (353.67–834.74) | 50.52 (44.88–54.90) |
| First call after staging, ms | 2.84 (1.81–3.81) | 364.16 (298.66–690.73) |
| Staging launch through error, ms | 419.48 (355.47–836.69) | 419.05 (345.02–735.61) |
| Fresh process discovery, ms | 132.34 (97.09–206.75) | 9.85 (7.23–14.99) |
| First call in fresh process, ms | 1.93 (1.73–15.07) | 98.73 (80.65–182.56) |
| Fresh launch through error, ms | 135.37 (98.84–221.82) | 106.31 (88.35–195.93) |
| Sum of idle RSS, MiB | 161.69 (161.39–162.00) | 18.44 (18.39–18.44) |
| Sum of macOS physical footprint, MiB | 105.15 (104.83–105.43) | 11.94 (11.89–11.94) |
| Idle processes | 16 | 8 |

Discovery starts before spawning the registered command and ends after parsing
and comparing every response against the real release by ID, including the target prefix added by the bridge. The first call is a
synthetic local screen_info request stopped by missing configuration. It excludes
authentication, SSH and desktop work. All 108 discoveries matched, all 28 calls
returned the expected error and all 28 subsequent lists matched. Zero unexpected
failures. Memory includes each launcher and its children 200 ms after discovery.
RSS can count shared pages repeatedly. Physical footprint uses Darwin
proc_pid_rusage v0. No fleet-wide savings are extrapolated.

The 18-core host was busy (one-minute load 29.31 at start, compiler and Node
jobs), so compare within alternating pairs. In a separate CPU check with
getrusage through EOF, the old child processes used 117–119 ms versus 5.1–5.2 ms
for the new one. Python -X importtime attributed 95 ms to importing launch alone,
including hostname lookup. Avoiding Python and the second executable removes most
of the launch work. Scheduling under load adds variability. The serial harness itself used 2.4–3.1 ms of CPU per
discovery in the CPU check, a substantial part of the remaining spawn, pipe and
JSON latency. This measures the client-visible exchange, not server CPU alone.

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

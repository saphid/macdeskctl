Premise under test: starting Python for every client dominates discovery even though
the pinned release can answer the entire discovery sequence by itself. Expect a
single native launcher to cut median fresh-process discovery time by at least 10x
and reduce idle resident memory, shifting Python startup to first use.

## Premise test before editing the launcher

Five alternating starts on Forgebook returned equal JSON by ID for initialize,
initialized notification, tools/list (all nine definitions) and ping. The installed
wrapper took 250, 229, 313, 511 and 347 ms versus 8, 20, 55, 11 and 13 ms for
the installed credential-free release alone. This ruled out schema generation as
the main cost. The direct binary is a diagnostic control, not a usable replacement
for the launcher. An intermediate version retaining the shell entry point measured
111.93 vs 20.53 ms median under load. The native executable now owns the CLI too.

## Staged launcher results

Fresh-process discovery was **15.1× faster** on Forgebook. The first launch after
copying the executables was 5.4× faster. The first tool call now pays for Python.
The overlapping total ranges give no clear speedup through first use.

Medians with min–max, 30 December 2026. Seven alternating pairs per timing,
five pairs of eight concurrent clients for memory. Each pair used new empty homes.
The first launch starts without local Python bytecode. The second starts new
processes from those same installs. Neither purges the OS disk cache.

| Measurement | 82c1689 | Native |
|---|---:|---:|
| First discovery after staging, ms | 196.75 (185.10–394.04) | 36.30 (35.00–40.43) |
| First call after staging, ms | 1.87 (1.56–1.91) | 161.77 (146.19–269.75) |
| Staging launch through error, ms | 198.31 (187.01–395.92) | 196.77 (184.00–306.05) |
| Fresh process discovery, ms | 50.32 (48.70–71.31) | 3.33 (3.19–4.57) |
| First call in fresh process, ms | 1.72 (1.34–1.88) | 44.30 (37.39–55.42) |
| Fresh launch through error, ms | 52.05 (50.09–73.19) | 47.63 (40.58–60.00) |
| Sum of idle RSS, MiB | 156.20 (155.80–156.38) | 18.17 (18.12–18.30) |
| Sum of macOS physical footprint, MiB | 99.93 (99.38–100.08) | 11.67 (11.63–11.80) |
| Idle processes | 16 | 8 |

Discovery starts before spawning the registered command and ends after parsing
and comparing every response against the real release by ID. The first call is a
synthetic local screen_info request stopped by missing configuration. It excludes
authentication, SSH and desktop work. All 108 discoveries matched, all 28 calls
returned the expected error and all 28 subsequent lists matched. Zero unexpected
failures. Memory includes each launcher and its children 200 ms after discovery.
RSS can count shared pages repeatedly. Physical footprint uses Darwin
proc_pid_rusage v0. No fleet-wide savings are extrapolated.

The 18-core host was busy (one-minute load 76.64 at start, compiler and Node
jobs), so compare within alternating pairs. In a separate CPU check with
getrusage through EOF, the old child processes used 61–66 ms versus 3.0–3.2 ms
for the new one. Python -X importtime attributed 33 ms to importing launch alone,
including hostname lookup. Avoiding Python and the second executable accounts
for the 47 ms median saving. The serial harness itself used 1.8–1.9 ms of CPU per
discovery in the CPU check, a substantial part of the remaining spawn, pipe and
JSON latency. This measures the client-visible exchange, not server CPU alone.

## Reproduce

On a Book with the matching installed Peephole release, from the repository root
with 82c1689 available locally, run

```sh
cargo build --manifest-path peephole/discovery/Cargo.toml --release --locked -j2
/usr/bin/python3 -m unittest discover -s tests
/usr/bin/python3 tests/benchmark_discovery.py
```

The harness stages both entry points without installing them. Only the release
binary is reused. The local shim used arm64 Rust 1.97.1 with the committed lock.
The fleet installer uses the upstream dated nightly for both architectures.
The fleet build, deployment and live connections were outside this experiment.

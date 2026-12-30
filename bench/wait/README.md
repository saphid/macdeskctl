# Wait CPU experiment

Premise before edits. Reusing the crop and comparing every row should reduce CPU on late sparse changes, but full scans may erase savings on early changes. Only add a bounded comparison if the full scan still dominates. Expect lower release process CPU for small changes, with unchanged update pacing and settle latency.

## Reproduction

Run `bash bench/wait/reproduce.sh` at the candidate commit on Apple Silicon with the repo's Rust nightly and locked dependencies. The script builds the original vendor tree and current source in separate targets, then runs the loopback harness and isolated probe. It leaves both binaries and raw logs in a fresh directory under the ignored Cargo target. The measured original came from a concurrent Bookscreen build of the same archived tree (recursive diff clean), using the same pinned toolchain and release options. No installed client or desktop session is involved.

The isolated probe models three strategies, in order. Mode 0 uses matches and a replacement crop on mismatch. Mode 1 compares all rows, copying differing rows in place. Mode 2 clips the exact comparison to one known destination. Each trace starts with a 3456×2234 crop and runs 20 changes plus a final equal repaint. Seven measured rounds after one warmup, same process. It checks 2,058 reference results and baseline bytes before measuring, then checks every timed result and final bytes. The original premise run used rustc 1.97.1 with opt-level 3, fat LTO and one codegen unit. The reproduction uses the pinned nightly throughout. Probe times are hot wall times and should not be subtracted from process CPU in a separate run.

The loopback harness launches a fresh view-only release MCP server per trial, negotiates RFB None on ephemeral IPv4 loopback and primes the whole frame. Timing starts before writing the wait RPC and ends at its response. CPU is the server's user plus system time from macOS proc_pid_rusage, with Mach timebase conversion. Generator CPU is separate. One warmup pair then five alternating original/candidate pairs per case. Every nonstatic batch requires an incremental update request. The driver checks success, expected first and last change times against the send trace, the 300 ms settle delay or the quiet timeout, and process exit. Assertions must be enabled.

- Top and bottom send six 128×128 RAW changes at opposite corners.
- Static sends nothing. Identical sends five repaints containing the initial pixels.
- Burst and ZRLE send 20 bottom-right changes and one identical repaint, using RAW or four solid ZRLE tiles respectively.
- Large sends three 2048×2048 RAW changes, above the optimization threshold.
- Skipped sends a change followed immediately by eight unrelated equal updates in one write. Scheduling may coalesce notifications. A separate Rust test forces coalescing deterministically.
- Slow pauses 160 ms after the first 8 KiB of each of four RAW changes.

## What limits the gain

The premise probe found a regression at the top left when comparing every row in place (11.49 to 18.26 ms), even though the bottom right improved (28.60 to 19.45 ms). The original match exits on the first mismatch. Clipping made both positions cheaper. The 2048² case overlapped the reference, so the implementation caps the destination at 262,144 pixels, the area of the tested 512² case. See [premise measurements](probe.txt) for side length, top-left flag, mode, then median [min, max] milliseconds for initial crop, comparison work and total. The checked-in probe now exercises the actual helper in place of the prototype.

For 20 changes the original writes 20 × 23,162,112 bytes of replacement crops. The candidate writes at most 20 × 49,152 bytes for 128² damage, saving 462,259,200 bytes. It also avoids comparing the untouched prefix. The mandatory initial crop, decode, socket and RPC work remain. A static call still pays for the initial crop. At ten update requests per second, frame delivery and the settle delay dominate elapsed time. No inference about battery or live desktop workload.

## Release evidence

Apple Silicon, 18 logical CPUs, other builds active. The one-minute load average started at 23.24. Both binaries used rustc 1.101.0-nightly (7189d39d9), locked dependencies, one Cargo job, fat LTO, one codegen unit, stripped symbols and the aarch64-apple-darwin target. SHA-256 digests follow.

```text
a9668c9ea730b193f8107d642aa4c66fdf9a31e24241df3322f714074aad74aa  before
b9b2039832d644cb8a827cc6c31ea58f6605e00d4670c4d8c7bec1ac9e4b22d1  after
```

The [release results](results.txt) give median [min, max] milliseconds for server CPU, RPC latency and generator CPU, in that order. All 108 RPCs including warmups passed, with 804 update batches confirmed. The final load average was 21.64. The 98 Rust tests passed with `cargo test --locked -j1 -- --test-threads=1` in the vendor directory. The production helper also passed the probe's 2,058 reference comparisons on the pinned nightly.

The RAW burst used 54.94 → 9.27 ms of server CPU (83% less), with median latency 2253 → 2250 ms. ZRLE used 38.51 → 9.05 ms. Both corners, identical repaints and delayed payloads showed lower CPU. Static, large and skipped cases had overlapping ranges. Latency ranges overlapped throughout. These synthetic results do not establish a tenfold end-to-end improvement.

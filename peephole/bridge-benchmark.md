# Warm screenshot relay

The large synthetic texture took **18.7% less time** at the median. The
synthetic UI improved by less. The flat control showed no clear change.

## Reproduce

On a Book with the release binary from 99128c1 installed and that commit
available locally, run these commands from the repository root.

```sh
/usr/bin/python3 -B -m unittest discover -s tests
/usr/bin/python3 -B tests/benchmark_bridge.py
```

The [probe](../tests/benchmark_bridge.py) loads the baseline launcher from Git
and the candidate from the checkout. Both use the same view-only binary and
a synthetic loopback RFB server in place of the authenticated route. No
desktop, login, network tunnel or input is involved.

## Premise and check before editing

If re-encoding a parsed result takes a material share of a large warm call,
removing it could cut latency by at least 10%. In a separate baseline probe
the 6,362,043-byte reply took 64.684 ms bridged vs 36.190 ms direct
(medians of five runs each). Parsing took 8.382 ms CPU and compact JSON
serialization plus encoding took 15.800 ms. Flat serialization cost 0.055 ms.
That supported testing the change while keeping the parser.

## Results

Forgebook, macOS arm64, system Python 3.9.6, 18 logical cores, one-minute
load 14.00 before the comparison. Seven alternating baseline/candidate pairs
per fixture. Each fresh process initializes and warms up once, then makes four
sequential calls. Each sample is their median from request write through
reading the full reply line. Validation runs outside the timer.

| Fixture | Reply bytes | Baseline ms, median (range) | Candidate ms, median (range) | Parse / re-encode CPU ms |
| --- | ---: | ---: | ---: | ---: |
| Flat | 34,951 | 21.441 (20.938–24.324) | 21.851 (21.018–22.673) | 0.043 / 0.083 |
| UI blocks and textured sidebar | 1,511,679 | 34.753 (34.072–37.999) | 31.844 (29.731–33.335) | 1.545 / 2.801 |
| Random texture | 6,362,043 | 62.831 (59.534–68.160) | 51.100 (50.494–51.966) | 6.269 / 10.909 |

All 225 screenshots including warmups and direct references succeeded.
The probe checks IDs, tool success, PNG decoding from base64, dimensions
and complete result equality against the direct binary. It also compares
the final candidate line in each run byte for byte with the direct line.

CPU columns are seven separate baseline codec measurements on each actual
reply. Texture serialization ranged from 10.042 to 12.807 ms, consistent
with the observed 11.731 ms saving. The server still scales and compresses
the image, and the bridge still reads, parses and writes the entire response.
The 3456×2234 source stays fixed during each session. This measures warm
MCP calls with the default 1568-pixel long edge. Live desktop changes,
login, SSH and client-side rendering can change the relative benefit.

## Compatibility

The relay tests cover incomplete EOF, invalid UTF-8, ambiguous IDs, stale
messages, cancellation after a complete read, independent clients, list
prefixes and errors. The patch also passed the discovery and relay tests
staged together with PR #2 at 5d6a1a7 using its matching native release
launcher. Keep that launcher paired with its Python handoff implementation.

The child must emit newline-terminated UTF-8 JSON objects with unique fields
and string or integer request IDs. Invalid frames reset the child. Clients
can now see the original spacing and Unicode escaping of matching results.

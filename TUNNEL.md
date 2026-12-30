# Peephole tunnel readiness

Premise before editing: the 80 ms sleep dominates the first tool call and
reconnect when a control socket appears in 5 ms. If true, checks will
cluster near the next tick even with real filesystem publication and child
startup. Expect lower median first and reconnect latency in that fixture,
a smaller effect at 410 ms and no change to warm calls.

Before editing, a simulated clock with no process costs showed 79 and 81 ms
readiness checked at 80 and 160 ms, respectively. A 9521 ms socket timed out.
A separate profile attributed 177 of 193 ms across two 5 ms openings to sleep.
The process fixture contradicted the stronger premise. Across four 5 ms
openings the socket waited 1–80 ms for detection but calls took 473–571 ms,
including 136–229 ms just for the simulated check process. Target the
avoidable polling component and the missed final check. Process startup and
scheduling under load can swamp the effect on whole calls.

## Reproduce from the checkout

```sh
/usr/bin/python3 -IB -m unittest discover -s tests -p test_tunnel.py
/usr/bin/python3 -IB tests/bench_tunnel.py 5
```

The first command uses a controlled clock. The second alternates the route
from 82c1689 and the checkout in the same launcher, one session at a time,
with a 250 ms pause between samples. A Python child waits the specified
delay **after interpreter startup**, then renames a listening Unix socket
into place in a private temporary directory. Poll lag runs from publication
to invocation of the verifier, which connects in another child and reads the
publication timestamp. Both processes use CLOCK_MONOTONIC for a common
origin on macOS Python 3.9. The TCP port allocator is stubbed.

Whole calls run from yielding a tools/call line to receiving the reply.
They include process teardown, tunnel startup, verification, a dummy login
subprocess, password pipe, echo process and handshake. Discovery has already
run. The echo process exits after receiving call 5. Call 6 reconnects.
The harness verifies replies and delivery order, including a separate
untimed drop before sending. No SSH, external network, real credentials,
desktop work or real image payloads are involved.

## Results

Five samples per side per delay, ms median [min,max]. The 18-core Mac
was very busy (one-minute load over 300 during measurement, concurrent
compilers). All 20 timed sessions passed, with 40 verified opens, 20
expected drops, no duplicates and no unexpected errors.

| Delay | Metric | Base | Edit |
|---|---|---|---|
| 5 | First poll lag | 45.4 [5.5,89.3] | 5.9 [5.0,17.8] |
| 5 | Reconnect poll lag | 5.7 [3.2,33.2] | 8.2 [5.5,16.2] |
| 5 | First check process | 109.2 [72.8,127.3] | 77.3 [67.0,146.1] |
| 5 | Reconnect check process | 73.8 [70.4,113.3] | 99.7 [68.3,134.8] |
| 5 | First call | 396.6 [257.6,402.8] | 263.2 [230.5,386.7] |
| 5 | Reconnect | 265.3 [250.3,421.2] | 298.5 [228.5,346.1] |
| 5 | Warm | 0.1 [0.0,2.9] | 0.2 [0.1,0.8] |
| 410 | First poll lag | 43.6 [11.5,68.8] | 6.9 [0.5,56.1] |
| 410 | Reconnect poll lag | 20.4 [6.7,80.3] | 12.6 [1.7,49.3] |
| 410 | First check process | 86.2 [71.6,139.5] | 94.2 [72.5,189.7] |
| 410 | Reconnect check process | 69.9 [65.8,144.6] | 78.5 [73.4,105.7] |
| 410 | First call | 714.5 [687.4,824.2] | 696.6 [653.3,1331.4] |
| 410 | Reconnect | 707.2 [667.7,958.7] | 757.8 [652.9,795.8] |
| 410 | Warm | 0.3 [0.1,3.5] | 0.3 [0.1,7.4] |

Whole-call improvement is inconclusive. Baseline poll lag was about 11%
and 6% of first-call time by ratio of medians, and 2% and 3% on reconnect.
The 133 ms first-call difference exceeds the polling savings. Process
startup and scheduling varied substantially. Reconnect medians rose in
both cases within overlapping ranges.

The deterministic benefit is a 10 ms requested sleep cap during the
first half second, then the original 80 ms cap, with a final readiness
check on waking at the deadline. This trades about 44 additional local
polls on slow starts for earlier checks. Scheduling can overshoot the
deadline, and verification retains its separate three-second timeout.

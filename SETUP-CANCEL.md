# Cancelling Peephole tunnel setup

The premise was that waiting for the SSH control socket held the only worker
even after cancellation or EOF. Before editing, a timer-created control file
confirmed this on 99128c1. All 20 interrupted setups reached the fake login.
Moving readiness from 5 to 410 ms moved median delays from about 90 to 440 ms.

## Reproduction

Run from the repository root on macOS. The test uses the launcher's reader,
worker, temporary directory, route loop, exchange and teardown. It replaces
the socket, child, SSH check and login. The first missing socket poll signals
the reader. Subsequent polls see readiness after the chosen delay. Time runs
from issuing cancellation to the next list reply, or from ending stdin to
return from main. No desktop or credentials are needed.

```sh
PYTHONPATH=tests python3 -B - <<'PY'
import statistics, subprocess, types
import test_setup_cancel as test

edit = test.launch
base = types.ModuleType("baseline")
base.__file__ = edit.__file__
exec(subprocess.check_output(["git", "show", "99128c1:peephole/launch.py"]), vars(base))
for delay in (.005, .410):
    for mode in ("cancel", "eof"):
        rows = {"base": [], "edit": []}
        for _ in range(7):
            for key, test.launch in [("base", base), ("edit", edit)]:
                ms, checks, logins = test.sample(mode, delay)
                assert checks == logins == int(key == "base")
                rows[key].append(ms)
        for key, xs in rows.items():
            print(delay, mode, key, statistics.median(xs), min(xs), max(xs))
PY
```

Seven alternating pairs per row on a busy 18-core Mac. Times in ms are
median [min, max]. Scheduler noise affects the short measurements.

| Readiness | End point | 99128c1 | Interruptible wait |
|---|---|---|---|
| 5 ms | List reply | 86.33 [83.33, 93.15] | 1.24 [0.89, 3.46] |
| 5 ms | EOF return | 90.91 [83.93, 90.99] | 0.41 [0.37, 0.59] |
| 410 ms | List reply | 434.33 [423.22, 444.95] | 0.95 [0.66, 2.72] |
| 410 ms | EOF return | 442.00 [428.54, 448.93] | 0.50 [0.36, 0.75] |

All 56 runs closed the tunnel and delivered zero cancelled calls. All 28
list replies matched. Verification and login ran on 28/28 baseline setups
and 0/28 changed setups. The saving comes from skipping the remaining polls
and unnecessary setup. Real SSH termination can add latency. Cancellation
after the last check can race with command startup. An already running
verification or credential lookup still has its existing timeout.

## Combining with PR #1 (ce51f18)

Keep that PR's monotonic deadline, final poll and adaptive interval. Replace
its sleep with `if cancelled.wait(min(interval, deadline - now)):` and raise
the same cancellation error as here. Keep both checks before verification
and login. In its tunnel tests pass a fake event to route and server with
`wait=self.sleep` and `is_set=lambda: False`. This combination passed the
tunnel and cancellation tests in a scratch copy. Its historical benchmark
loads an older launcher with a one-argument route, so wrap the edited route
with a fresh unset event when benchmarking against that launcher.

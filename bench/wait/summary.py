"""Summarize the probe and loopback trial logs, excluding warmups."""
from collections import defaultdict
import statistics
import sys

def stats(xs):
    return f"{statistics.median(xs):.2f} [{min(xs):.2f}, {max(xs):.2f}]"

rows = defaultdict(list)
for line in open(sys.argv[1]):
    fields = line.split()
    if fields[0] == "2058": continue
    if len(fields) == 7:
        size, top, rep, mode, initial, work, total = fields
        if int(rep):
            rows[size, top, mode].append([float(f)/1e6 for f in (initial, work, total)])
    else:
        rep, binary, case, cpu, wall, generator, requests = fields[:7]
        if int(rep):
            rows[case, binary.split("/")[-1]].append(list(map(float, (cpu, wall, generator))))
for key, items in rows.items():
    assert len(items) == (7 if len(key) == 3 else 5)
    print(*key, *(stats(col) for col in zip(*items)))

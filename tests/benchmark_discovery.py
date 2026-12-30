"""macOS launcher comparison. Run with /usr/bin/python3, without -O."""
import contextlib
import ctypes
import json
import signal
import statistics
import subprocess as sp
import time

from test_discovery import BINARY, LOCAL, CALL, LIST, discovery, staged


@contextlib.contextmanager
def client(side):
    cmd, env = side
    with sp.Popen(cmd, env=env, stdin=sp.PIPE, stdout=sp.PIPE) as proc:
        try:
            yield proc
        finally:
            proc.stdin.close()
            try:
                assert proc.wait(timeout=5) == 0
            except sp.TimeoutExpired:
                proc.kill()
                raise


def exchange(proc, data, count):
    proc.stdin.write(data)
    proc.stdin.flush()
    replies = [json.loads(proc.stdout.readline()) for _ in range(count)]
    assert len({r["id"] for r in replies}) == count
    return {r["id"]: r for r in replies}


def footprint(pid):
    # Darwin sys/resource.h, rusage_info_v0: UUID followed by ten uint64 fields.
    info = (ctypes.c_uint64 * 12)()
    if ctypes.CDLL(None).proc_pid_rusage(pid, 0, ctypes.byref(info)):
        raise RuntimeError("proc_pid_rusage failed")
    return info[9] / (1024**2)


def idle(side, old, expected, data):
    with contextlib.ExitStack() as stack:
        clients = [stack.enter_context(client(side)) for _ in range(8)]
        for p in clients:
            assert exchange(p, data, 3) == expected
        time.sleep(.2)
        rows = sp.check_output(["ps", "-axo", "pid=,ppid=,rss="], text=True)
        roots = {p.pid for p in clients}
        rss = {int(pid): int(r) for pid, parent, r in map(str.split, rows.splitlines())
               if int(pid) in roots or int(parent) in roots}
        assert len(rss) == len(roots) * (2 if old else 1) and min(rss.values()) > 0
        return sum(rss.values()) / 1024, sum(map(footprint, rss))


def measure(side, data, expected, success=False):
    start = time.perf_counter()
    with client(side) as p:
        assert exchange(p, data, 3) == expected
        ready = time.perf_counter()
        reply = exchange(p, CALL, 1)[3]["result"]
        if success:
            assert reply == {"content": [{"type": "text", "text": LOCAL + ":ok"}]}
        else:
            assert reply["isError"] and "items.json" in reply["content"][0]["text"]
        end = time.perf_counter()
        assert exchange(p, LIST, 1)[4]["result"] == expected[0]["result"]
    return [(ready-start)*1000, (end-ready)*1000, (end-start)*1000]


def run():
    data = discovery()
    with client(([BINARY, "--host", "127.0.0.1", "--port", "1"], {})) as p:
        expected = exchange(p, data, 3)
        tools = expected[0]["result"]["tools"]
        assert len(tools) == 9
        for tool in tools:
            tool["description"] = f"{LOCAL} shared desktop. " + tool.get("description", "")
    rows = {}
    for i in range(7):
        with staged(True) as base, staged() as new:
            for phase in ("first after staging", "fresh process", "idle"):
                if phase == "idle" and i >= 5:
                    continue
                for label, side in (("base", base), ("new", new)):
                    signal.alarm(60)
                    if phase == "idle":
                        sample = idle(side, label == "base", expected, data)
                    else:
                        sample = measure(side, data, expected)
                    signal.alarm(0)
                    rows.setdefault((phase, label), []).append(sample)
                    print(phase, label, *[round(x, 2) for x in sample], flush=True)
    with staged(True, success=True) as base, staged(success=True) as new:
        for i in range(8):
            for label, side in (("base", base), ("new", new)):
                signal.alarm(30)
                sample = measure(side, data, expected, success=True)
                signal.alarm(0)
                if i:  # warm each staged copy once before fresh-process timing
                    rows.setdefault(("synthetic success", label), []).append(sample)
    for (phase, label), runs in rows.items():
        names = ("RSS MiB", "footprint MiB") if phase == "idle" else ("discovery", "first call", "total")
        for name, values in zip(names, zip(*runs)):
            print(phase, label, name, *(round(f(values), 2) for f in (statistics.median, min, max)))
    print("124 validated discoveries, 28 expected tool errors, 16 synthetic successes, 44 follow-up lists, 0 unexpected failures")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Requires assertions")
    run()

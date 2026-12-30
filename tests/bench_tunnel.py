"""Isolated launcher benchmark. See TUNNEL.md. No real SSH, login or desktop."""
import contextlib
import io
import json
from pathlib import Path
import statistics
import subprocess
import sys
import time
from types import SimpleNamespace
from unittest.mock import patch

assert __debug__
root = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(root / "peephole"))
import launch

# Separate processes for discovery, master, check, login and authenticated server.
master = """
import os, socket, sys, time
path, delay = sys.argv[1:]
time.sleep(float(delay))
s = socket.socket(socket.AF_UNIX)
s.bind(path + '.tmp')
s.listen()
os.rename(path + '.tmp', path)
stamp = time.clock_gettime(time.CLOCK_MONOTONIC)
conn, _ = s.accept()
conn.sendall(str(stamp).encode())
time.sleep(30)
"""
check = """
import socket, sys
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
print(s.recv(100).decode())
"""
echo = """
import json, os, sys
active = len(sys.argv) > 1
if active:
    assert os.read(int(sys.argv[1]), 64) == b'dummy'
history = []
for line in sys.stdin:
    req = json.loads(line)
    history.append(req['method'])
    if req['method'] == 'tools/call':
        assert active and history[:2] == ['initialize', 'notifications/initialized']
        print(req['id'], file=sys.stderr, flush=True)
        if req['id'] == 5:
            break
    if 'id' in req:
        print(json.dumps(dict(id=req['id'], result=req['id'])), flush=True)
"""
python = [sys.executable, "-IS", "-c"]


def sample(route, delay, drop_before=False):
    tunnels = []
    starts, ends, received, polls, verified, logins = {}, {}, [], [], [], []
    now = lambda: time.clock_gettime(time.CLOCK_MONOTONIC)

    def requests():
        for i, method in enumerate(["initialize", "notifications/initialized", "tools/list"]
                                   + ["tools/call"] * 4):
            req = dict(method=method)
            if i != 1:
                req["id"] = i
            data = (json.dumps(req) + "\n").encode()
            if i == 5 and drop_before:
                tunnels[-1].terminate()
                tunnels[-1].wait(timeout=3)
            starts[i] = now()
            yield data

    class Output(io.BytesIO):
        def write(self, data):
            stamp = now()
            for line in data.splitlines():
                if not line.strip():
                    continue
                msg = json.loads(line)
                i = msg["id"]
                assert i not in ends
                if i == 5:
                    assert msg["result"]["isError"]
                else:
                    assert msg["result"] == i
                ends[i] = stamp
            return super().write(data)

    real_child = launch.child

    @contextlib.contextmanager
    def child(args, **kwargs):
        if "-M" in args:
            path = args[args.index("-S") + 1]
            with real_child(python + [master, path, str(delay)]) as proc:
                tunnels.append(proc)
                yield proc
        else:
            fds = kwargs["pass_fds"]
            with real_child(python + [echo, *map(str, fds)], stderr=subprocess.PIPE,
                            **kwargs) as proc:
                yield proc
            received.extend(map(int, proc.stderr.read().split()))
            proc.stderr.close()
            proc.stdin.close()
            proc.stdout.close()

    def verify(args, **kwargs):
        detected = now()
        assert args[-3:] == ["-O", "check", "there"]
        path = args[args.index("-S") + 1]
        result = subprocess.run(python + [check, path], stdout=subprocess.PIPE, **kwargs)
        polls.append(detected - float(result.stdout))
        verified.append(now() - detected)

    def login(target):
        assert len(verified) == len(logins) + 1
        logins.append(target)
        return "fake", subprocess.check_output(["/bin/echo", "dummy"], text=True).strip()

    sock = SimpleNamespace(bind=lambda addr: None, getsockname=lambda: ("fake", 1234))
    out = io.TextIOWrapper(Output(), encoding="utf8", write_through=True)
    with patch.dict(vars(launch), route=route, child=child, read_login=login,
                    LOCAL="here", BOOKS=("here", "there"),
                    socket=SimpleNamespace(socket=lambda: contextlib.nullcontext(sock)),
                    sp=SimpleNamespace(**{**vars(subprocess), "run": verify})), \
            patch.object(sys, "stdin", SimpleNamespace(buffer=requests())), \
            contextlib.redirect_stdout(out):
        launch.main("there")
    assert list(ends) == [0, 2, 3, 4, 5, 6]
    assert received == ([3, 4, 6] if drop_before else [3, 4, 5, 6])
    assert logins == ["there", "there"]
    assert all(0 <= wait <= ends[i] - starts[i] for wait, i in zip(polls, (3, 6)))
    return [*polls, *verified, *(ends[i] - starts[i] for i in (3, 6, 4))]


if __name__ == "__main__":
    source = subprocess.check_output(["git", "show", "82c1689:peephole/launch.py"], cwd=root)
    current = launch.route
    # Both versions resolve the same patched launcher dependencies.
    exec(source, vars(launch))
    routes = {"base": launch.route, "edit": current}
    print("ms median[min,max] poll1 poll2 check1 check2 first reconnect warm")
    for delay in (.005, .410):
        rows = {key: [] for key in routes}
        for _ in range(int(sys.argv[1])):
            for key, route in routes.items():
                rows[key].append(sample(route, delay))
                time.sleep(.25)
        for key, values in rows.items():
            print(delay, key, *["%.1f[%.1f,%.1f]" % (1000 * statistics.median(xs),
                  1000 * min(xs), 1000 * max(xs)) for xs in zip(*values)], flush=True)
    sample(current, .005, drop_before=True)
    print("All samples verified, zero unexpected failures")

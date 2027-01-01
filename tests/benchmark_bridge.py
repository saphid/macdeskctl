"""Compare warm screenshot round trips against 99128c1 on a Book.
Run /usr/bin/python3 -B tests/benchmark_bridge.py with a matching release binary.
Only the synthetic loopback server is used. No desktop or login required.
"""

from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import struct
import base64
import contextlib
import json
import random
import socket
import statistics
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
BINARY = Path.home() / ".local/share/peephole/peephole"
WIRE = [
    dict(
        id=1,
        method="initialize",
        params=dict(
            protocolVersion="2025-06-18", capabilities={}, clientInfo=dict(name="probe", version="1")
        ),
    ),
    dict(method="notifications/initialized"),
]


W, H = 3456, 2234


def serve(listener, data):
    with listener.accept()[0] as conn:
        conn.settimeout(10)
        with conn.makefile("rb") as reader:
            conn.sendall(b"RFB 003.008\n")
            assert reader.read(12) == b"RFB 003.008\n"
            conn.sendall(b"\1\1")
            assert reader.read(1) == b"\1"
            conn.sendall(bytes(4))
            assert reader.read(1) == b"\1"
            fmt = struct.pack(">BBBBHHHBBBxxx", 32, 24, 0, 1, 255, 255, 255, 0, 8, 16)
            conn.sendall(struct.pack(">HH", W, H) + fmt + struct.pack(">I", 4) + b"test")
            assert reader.read(20) == bytes(4) + fmt
            header = reader.read(4)
            assert header[0] == 2
            reader.read(int.from_bytes(header[2:], "big") * 4)
            assert reader.read(10) == struct.pack(">BBHHHH", 3, 0, 0, 0, W, H)
            conn.sendall(struct.pack(">BBHHHHHi", 0, 0, 1, 0, 0, W, H, 0))
            conn.sendall(data)
            while True:
                request = reader.read(10)
                if not request:
                    break
                assert request[:2] == b"\3\1"


def child():
    sys.path.insert(0, str(ROOT / "peephole"))
    if sys.argv[1] == "before":
        import types

        launch = types.ModuleType("launch")
        launch.__file__ = str(ROOT / "peephole/launch.py")
        source = subprocess.check_output(["git", "show", "99128c1:peephole/launch.py"], cwd=ROOT)
        exec(compile(source, launch.__file__, "exec"), launch.__dict__)
    else:
        import launch

    @contextlib.contextmanager
    def fake(target=None):
        with launch.child(sys.argv[2:], env={}, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            yield proc, None

    launch.server = fake
    launch.main(launch.LOCAL)


def run(listener, data, via, pool, refs):
    future = pool.submit(serve, listener, data)
    cmd = [BINARY, "--host", "127.0.0.1", "--port", str(listener.getsockname()[1]), "--view-only"]
    if via != "direct":
        cmd = [sys.executable, "-B", __file__, via, *cmd]
    with subprocess.Popen(cmd, env={}, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
        try:
            p.stdin.write(b"".join(json.dumps(dict(jsonrpc="2.0", **m)).encode() + b"\n" for m in WIRE))
            p.stdin.flush()
            assert "result" in json.loads(p.stdout.readline())
            warm = []
            for i in range(2, 7):
                req = (
                    json.dumps(
                        dict(
                            jsonrpc="2.0",
                            id=i,
                            method="tools/call",
                            params=dict(name="screenshot", arguments={}),
                        )
                    ).encode()
                    + b"\n"
                )
                start = time.monotonic_ns()
                p.stdin.write(req)
                p.stdin.flush()
                line = p.stdout.readline()
                ms = (time.monotonic_ns() - start) * 1e-6
                reply = json.loads(line)
                assert reply["id"] == i and not reply["result"].get("isError")
                png = base64.b64decode(reply["result"]["content"][0]["data"], validate=True)
                assert png.startswith(b"\x89PNG") and struct.unpack(">II", png[16:24]) == (1568, 1014)
                if not refs:
                    refs.append(reply["result"])
                assert refs[0] == reply["result"]
                if i > 2:
                    warm.append(ms)
            return statistics.median(warm), line
        finally:
            p.stdin.close()
            assert p.wait(timeout=5) == 0
            future.result(timeout=5)


def report(label, values):
    print(label, *(round(f(values), 3) for f in (statistics.median, min, max)), flush=True)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run without -O so validation is enabled")
    if len(sys.argv) > 1:
        child()
    else:
        with socket.socket() as listener, ThreadPoolExecutor(1) as pool:
            listener.bind(("127.0.0.1", 0))
            listener.listen()
            listener.settimeout(10)
            flat = b"\x25\x60\x50\0" * (W * H)
            texture = random.Random(17).randbytes(W * H * 4)
            # Repeated rows of synthetic text-like blocks with a textured sidebar.
            ui = bytearray(flat)
            for y in range(H):
                offset = y * W * 4
                ui[offset : offset + 2400] = texture[offset : offset + 2400]
                if y % 48 < 22:
                    for x in range(750, 3000, 100):
                        pos = offset + x * 4
                        ui[pos : pos + 320] = b"\xee" * 320
            for label, data in [("flat", flat), ("ui", ui), ("texture", texture)]:
                groups = {"before": [], "after": []}
                refs = []
                _, raw = run(listener, data, "direct", pool, refs)
                for _ in range(7):
                    for via, times in groups.items():
                        ms, line = run(listener, data, via, pool, refs)
                        times.append(ms)
                        if via == "after":
                            assert line == raw
                print(label, len(raw), "bytes, 75 verified screenshots")
                for via, times in groups.items():
                    report(via, times)
                    print([round(x, 2) for x in times])
                parse = []
                dump = []
                for i in range(7):
                    start = time.process_time_ns()
                    obj = json.loads(raw)
                    middle = time.process_time_ns()
                    out = json.dumps(obj, separators=(",", ":")).encode()
                    end = time.process_time_ns()
                    assert json.loads(out) == json.loads(line)
                    parse.append((middle - start) / 1e6)
                    dump.append((end - middle) / 1e6)
                report("parse cpu ms", parse)
                report("serialize cpu ms", dump)

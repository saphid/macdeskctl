"""Alternate two release clients through launch.exchange on a synthetic RFB desktop."""
import base64
from concurrent.futures import ThreadPoolExecutor
import contextlib
import ctypes
import json
from pathlib import Path
import random
import socket
import statistics
import struct
import subprocess
import sys
import time
from queue import Queue

WIRE = [
    b'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"probe","version":"1"}}}\n',
    b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n',
]

W, H = 3456, 2234


def serve(listener, data, commands, acks, lifecycle):
    connection(listener, data, commands, acks)
    if lifecycle:
        connection(listener, bytes(len(data)), commands, acks)


def connection(listener, data, commands, acks):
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
            expected = struct.pack(">BBHHHH", 3, 1, 0, 0, W, H)
            while True:
                # The next request acknowledges the update was applied under the write lock.
                assert reader.read(10) == expected
                acks.put(True)
                command = commands.get(timeout=10)
                if command is None:
                    return
                if command == "resize":
                    conn.sendall(struct.pack(">BBHHHHHi", 0, 0, 1, 0, 0, 800, 600, -223))
                    expected = struct.pack(">BBHHHH", 3, 0, 0, 0, 800, 600)
                else:
                    x, y, w, h, rgb = command
                    conn.sendall(struct.pack(">BBHHHHHi", 0, 0, 1, x, y, w, h, 0))
                    conn.sendall(bytes([*rgb, 0]) * (w*h))


def proxy():
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "peephole"))
    import launch

    @contextlib.contextmanager
    def loopback_server(target=None):
        with launch.child(sys.argv[2:], env={}, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
            yield child, None

    # Exercise the full discovery-to-live transition without login or a tunnel.
    launch.server = loopback_server
    launch.LOCAL = next(iter(launch.BOOKS))
    launch.main(launch.LOCAL)


def footprint(proxy_pid):
    # macOS rusage_info_v2, ri_phys_footprint follows the UUID and seven u64s.
    child = int(subprocess.check_output(["/usr/bin/pgrep", "-P", str(proxy_pid)]))
    info = (ctypes.c_uint64 * 128)()
    if ctypes.CDLL(None).proc_pid_rusage(child, 2, ctypes.byref(info)):
        raise RuntimeError("cannot measure the Rust child")
    return info[9] / 1048576


def measure(listener, data, binary, lifecycle=False, mixed=False):
    commands, acks = Queue(), Queue()
    workers = ThreadPoolExecutor(1)
    server = workers.submit(serve, listener, data, commands, acks, lifecycle)

    def update(command):
        commands.put(command)
        acks.get(timeout=10)

    cmd = [sys.executable, __file__, "proxy", binary, "--host", "127.0.0.1",
           "--port", str(listener.getsockname()[1]), "--view-only"]
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env={}) as p:
        try:
            p.stdin.write(b"".join(WIRE))
            p.stdin.flush()
            assert "result" in json.loads(p.stdout.readline())
            results = []

            def call(**args):
                ident = len(results) + 2
                request = json.dumps(dict(jsonrpc="2.0", id=ident, method="tools/call",
                    params=dict(name="screenshot", arguments=args))).encode() + b"\n"
                start = time.monotonic_ns()
                p.stdin.write(request)
                p.stdin.flush()
                line = p.stdout.readline()
                elapsed = (time.monotonic_ns() - start) / 1e6
                reply = json.loads(line)
                assert reply["id"] == ident and not reply["result"].get("isError")
                content = reply["result"]["content"]
                png = base64.b64decode(content[0]["data"], validate=True)
                assert png[:8] == b"\x89PNG\r\n\x1a\n"
                results.append((png, content[1]["text"]))
                return elapsed

            cold = call()
            acks.get(timeout=10)
            warm = statistics.median(call() for _ in range(4))
            assert struct.unpack(">II", results[0][0][16:24]) == (1568, 1014)
            assert all(item == results[0] for item in results)
            mib = footprint(p.pid)
            update((0, 0, 128, 128, (255, 0, 0)))
            changed = call()
            assert results[-1][0] != results[0][0]
            call(max_edge=640)
            assert struct.unpack(">I", results[-1][0][16:20]) == (640,)
            for x in (0, 240):
                call(region=dict(x=x, y=0, width=200, height=160))
            assert results[-1][0] != results[-2][0]
            if lifecycle:
                call()
                update(None)
                call()
                assert results[-1][0] != results[-2][0]
                update("resize")
                call()
                assert struct.unpack(">II", results[-1][0][16:24]) == (800, 600)
            times = [cold, warm, changed, mib]
            if mixed:
                # Cursor, selection, edits, then an open panel. Half the calls repeat.
                call()
                elapsed = []
                for patch, repeats in [
                    ((832, 320, 5, 28, (240, 240, 240)), 1),
                    ((720, 400, 580, 32, (60, 100, 160)), 0),
                    ((720, 400, 580, 32, (32, 35, 42)), 2),
                    ((744, 407, 116, 19, (104, 176, 137)), 0),
                    ((882, 407, 230, 19, (186, 199, 220)), 1),
                    ((2010, 220, 950, 1200, (66, 74, 90)), 2),
                ]:
                    update(patch)
                    elapsed.append(call())
                    assert results[-1][0] != results[-2][0]
                    for _ in range(repeats):
                        elapsed.append(call())
                        assert results[-1] == results[-2]
                times.append(statistics.mean(elapsed))
            return times, results
        finally:
            p.stdin.close()
            p.wait(timeout=5)
            commands.put(None)
            workers.shutdown()
            server.result()
            assert p.returncode == 0


def editor():
    rng = random.Random(17)
    yield 0, 0, W, H, 32, 35, 42
    yield 0, 0, 590, H, 45, 48, 56
    yield 0, 0, W, 95, 62, 65, 72
    yield 0, H-50, W, 50, 34, 110, 175
    for y in range(120, H-80, 40):
        yield 44, y, 20, 20, 116, 165, 233
        yield 96, y, rng.randrange(90, 380), 18, 180, 185, 193
        x = 720 + rng.randrange(6)*64
        for _ in range(rng.randrange(2, 15)):
            color = rng.choice([(186, 199, 220), (170, 136, 233), (104, 176, 137)])
            for _ in range(rng.randrange(2, 11)):
                yield x, y, 11, rng.randrange(10, 25), *color
                x += 16
            x += 22


def run(before, after):
    if Path(before).read_bytes() == Path(after).read_bytes():
        raise ValueError("identical executables, check Cargo target directories")
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        listener.settimeout(10)
        for label, rects in [
            ("editor", list(editor())),
            ("bands", [(0, 0, W//2, H, 128, 16, 16), (W//2, 0, W//2, H, 16, 128, 32)]),
            ("noise", []),
        ]:
            data = bytearray(W*H*4) if rects else random.Random(1).randbytes(W*H*4)
            for x, y, w, h, *rgb in rects:
                row = bytes([*rgb, 0])*w
                for j in range(y, y+h):
                    start = (j*W+x)*4
                    data[start:start+len(row)] = row
            samples = {}
            reference = None
            for _ in range(5):
                for binary in (before, after):
                    if Path(binary).name == "screenshot_render":
                        if not rects:
                            continue
                        lines = "".join(" ".join(map(str, r))+"\n" for r in rects)
                        micro = subprocess.run([binary], input=lines.encode(), capture_output=True, check=True)
                        assert micro.stdout == reference[0][0]
                        times = [statistics.median(map(float, micro.stderr.splitlines()))]
                    else:
                        times, results = measure(listener, data, binary, mixed=label == "editor")
                        if reference is None:
                            reference = results
                        assert reference == results
                    samples.setdefault(binary, []).append(times)
            if label == "editor" and Path(after).name != "screenshot_render":
                assert measure(listener, data, before, True)[1] == measure(listener, data, after, True)[1]
            for binary, values in samples.items():
                for phase, series in zip(["render"] if len(values[0]) == 1 else ["cold", "warm", "changed", "MiB", "mixed"], zip(*values)):
                    print(label, len(reference[0][0]), binary, phase, round(statistics.median(series), 3),
                          [round(ms, 3) for ms in series], flush=True)
    print("All responses validated, zero errors")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("run with Python assertions enabled")
    if sys.argv[1] == "proxy":
        proxy()
    else:
        run(*sys.argv[1:])

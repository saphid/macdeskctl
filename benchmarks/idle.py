"""macOS only. Run with unoptimized Python 3 and two release binary paths."""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
import ctypes
import json
import socket
import statistics
import struct
import subprocess
import time
import zlib

W, H = 3456, 2234
FIRST, SECOND = b"\x10\x20\x30", b"\xa0\xb0\xc0"


def footprint(pid):
    # sys/resource.h rusage_info_v2, ri_phys_footprint after uuid and 7 u64s.
    buf = (ctypes.c_uint64 * 128)()
    if ctypes.CDLL(None).proc_pid_rusage(pid, 2, ctypes.byref(buf)):
        raise RuntimeError("process changed during measurement")
    return buf[9] / 1048576


def frame(colour, zrle):
    if not zrle:
        return 0, (colour + b"\0") * (W * H)
    # Raw ZRLE tiles with a different solid marker at the top left on reconnect.
    # Deterministic, compressible stripes exercise arena growth and reuse.
    tiles = bytearray()
    for y in range(0, H, 64):
        for x in range(0, W, 64):
            tiles.append(0)
            rgb = colour if x < W // 2 else colour[::-1]
            tiles.extend(rgb * (min(64, W - x) * min(64, H - y)))
    encoder = zlib.compressobj()
    blob = encoder.compress(tiles) + encoder.flush(zlib.Z_SYNC_FLUSH)
    return 16, struct.pack(">I", len(blob)) + blob


def serve(listener, data, delay=0):
    with listener.accept()[0] as conn:
        conn.settimeout(15)
        with conn.makefile("rb") as reader:
            conn.sendall(b"RFB 003.008\n")
            assert reader.read(12) == b"RFB 003.008\n"
            if data is None:
                conn.sendall(b"\1\2")  # Unsupported without a password. No challenge or login.
                assert not reader.read(1)
                return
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
            time.sleep(delay)
            encoding, data = data
            conn.sendall(struct.pack(">BBHHHHHi", 0, 0, 1, 0, 0, W, H, encoding))
            conn.sendall(data)
            while True:
                request = reader.read(10)
                if not request:
                    break
                assert request == struct.pack(">BBHHHH", 3, 1, 0, 0, W, H)


def rpc(p, **message):
    p.stdin.write(json.dumps(dict(jsonrpc="2.0", **message)).encode() + b"\n")
    p.stdin.flush()
    if "id" in message:
        reply = json.loads(p.stdout.readline())
        assert reply["id"] == message["id"] and not reply["result"].get("isError"), reply.keys()
        return reply["result"]


def check_png(content, colour):
    png = base64.b64decode(content[0]["data"], validate=True)
    assert png[:8] == b"\x89PNG\r\n\x1a\n"
    assert struct.unpack(">IIBB", png[16:26]) == (1568, 1014, 8, 2)
    offset, compressed = 8, bytearray()
    while offset < len(png):
        n, kind = struct.unpack_from(">I4s", png, offset)
        if kind == b"IDAT":
            compressed.extend(png[offset + 8:offset + 8 + n])
        offset += 12 + n
    raw = zlib.decompress(compressed)
    # All five PNG filters predict zero at the first pixel.
    assert len(raw) == (1568 * 3 + 1) * 1014 and raw[1:4] == colour, raw[:4]
    return png


def run(binary, listener, pool, frames, profile=False, exercise=False):
    cmd = [binary, "--host", "127.0.0.1", "--port", str(listener.getsockname()[1]),
           "--idle-disconnect", "1"]
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env={}) as p:
        try:
            rpc(p, id=1, method="initialize", params=dict(protocolVersion="2025-06-18",
                capabilities={}, clientInfo=dict(name="probe", version="1")))
            rpc(p, method="notifications/initialized")

            def call(i, name):
                return rpc(p, id=i, method="tools/call", params=dict(name=name, arguments={}))["content"]

            before = footprint(p.pid)
            first = pool.submit(serve, listener, frames[0])
            info = call(2, "screen_info")[0]["text"]
            assert "connected to" in info and f"{W}x{H}" in info, info
            active = footprint(p.pid)
            if exercise:
                check_png(call(3, "screenshot"), FIRST)
            first.result(timeout=10)
            time.sleep(.1)
            idle = footprint(p.pid)
            if profile:
                summary = subprocess.check_output(["vmmap", "-summary", str(p.pid)], text=True)
                print(*(line for line in summary.splitlines() if "Malloc Large" in line), sep="\n")
            second = pool.submit(serve, listener, frames[1], 1.25 if exercise else 0)
            start = time.monotonic_ns()
            shot = call(4, "screenshot")
            elapsed = (time.monotonic_ns() - start) / 1e6
            png = check_png(shot, SECOND)
            assert call(5, "screen_info")[0]["text"] == info
            second.result(timeout=10)
            time.sleep(.1)
            after_shot = footprint(p.pid)
            if exercise:
                failure = pool.submit(serve, listener, None)
                failed = call(6, "screen_info")[0]["text"]
                assert "stopped" in failed and info[info.index("framebuffer:"):] in failed, failed
                failure.result(timeout=10)
        finally:
            p.stdin.close()
            try:
                code = p.wait(timeout=10)
            except subprocess.TimeoutExpired:
                p.kill()
                raise
            assert code == 0
        return (before, active, idle, elapsed, after_shot), png


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before")
    parser.add_argument("after")
    parser.add_argument("--zrle", action="store_true")
    parser.add_argument("--profile", action="store_true")
    parser.add_argument("--exercise", action="store_true", help="candidate only, delayed frame and failed reconnect")
    args = parser.parse_args()
    with socket.socket() as listener, ThreadPoolExecutor(1) as pool:
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        listener.settimeout(15)
        frames = [frame(colour, args.zrle) for colour in (FIRST, SECOND)]
        if args.exercise:
            run(args.after, listener, pool, frames, exercise=True)
            print("delayed frame and failed reconnect passed")
        else:
            rows = [[], []]
            reference = None
            for _ in range(1 if args.profile else 10):
                for i, binary in enumerate((args.before, args.after)):
                    sample, png = run(binary, listener, pool, frames, args.profile)
                    if reference is None:
                        reference = png
                    assert png == reference, "reconnected screenshot differs from baseline"
                    print(binary, *(round(v, 2) for v in sample), flush=True)
                    rows[i].append(sample)
            for side in rows:
                for label, values in zip(("before MiB", "active MiB", "idle MiB", "reconnect ms", "idle after shot MiB"), zip(*side)):
                    print(label, *(round(fn(values), 2) for fn in (statistics.median, min, max)))

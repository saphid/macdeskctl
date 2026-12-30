"""macOS only. Synthetic, view-only, ephemeral loopback MCP and RFB."""
import ctypes
import json
import select
import socket
import struct
import subprocess
import sys
import time
import zlib

W, H = 3456, 2234
lib = ctypes.CDLL(None)
tb = (ctypes.c_uint32 * 2)()
assert lib.mach_timebase_info(ctypes.byref(tb)) == 0


def cpu(pid):
    usage = (ctypes.c_uint64 * 128)()
    assert lib.proc_pid_rusage(pid, 2, ctypes.byref(usage)) == 0
    return (usage[2] + usage[3]) * tb[0] / tb[1] / 1e6


def wire(method, **kwargs):
    return json.dumps(dict(jsonrpc="2.0", method=method, **kwargs)).encode() + b"\n"


def patch(w, h, i, top=False):
    x, y = (0, 0) if top else (W-w, H-h)
    return struct.pack(">BBHHHHHi", 0, 0, 1, x, y, w, h, 0) + bytes([i, 20, 60, 0]) * (w*h)


def trial(binary, case, rep):
    def call(name, **args):
        p.stdin.write(wire("tools/call", id=3, params=dict(name=name, arguments=args)))
        p.stdin.flush()

    def result():
        assert select.select([p.stdout], [], [], 5)[0]
        r = json.loads(p.stdout.readline())["result"]
        assert not r.get("isError"), r
        return r["content"][0]["text"]

    def expect(data):
        assert c.recv(len(data), socket.MSG_WAITALL) == data

    def request(inc=1):
        expect(struct.pack(">BBHHHH", 3, inc, 0, 0, W, H))

    side = 2048 if case == "large" else 128
    count = dict(static=0, identical=5, large=3, slow=4, skipped=1, burst=20, zrle=20).get(case, 6)
    values = [0] * count if case == "identical" else list(range(1, count+1))
    if case in ("burst", "zrle"):
        values.append(count)
    packets = [patch(side, side, i, case == "top") for i in values]
    if case == "zrle":
        encoder = zlib.compressobj(1)
        packets = []
        for i in values:
            # Four solid 64x64 tiles in a single rectangle and one persistent stream.
            data = encoder.compress(bytes([1, i, 20, 60]) * 4) + encoder.flush(zlib.Z_SYNC_FLUSH)
            header = struct.pack(">BBHHHHHiI", 0, 0, 1, W-side, H-side, side, side, 16, len(data))
            packets.append(header + data)
    if case == "skipped":
        packets[0] += patch(1, 1, 0, True) * 8
    quiet = case in ("static", "identical")
    timeout = 750 if quiet else 4000
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        listener.settimeout(5)
        cmd = [binary, "--host", "127.0.0.1", "--port", str(listener.getsockname()[1]),
               "--view-only", "--max-edge", str(W)]
        with subprocess.Popen(cmd, env={"HOME": "."}, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
            p.stdin.write(wire("initialize", id=1, params=dict(protocolVersion="2025-06-18",
                          capabilities={}, clientInfo=dict(name="probe", version="1"))))
            p.stdin.write(wire("notifications/initialized"))
            p.stdin.flush()
            assert "result" in json.loads(p.stdout.readline())
            call("screen_info")
            c = listener.accept()[0]
            c.settimeout(5)
            c.sendall(b"RFB 003.008\n")
            expect(b"RFB 003.008\n")
            c.sendall(b"\1\1")
            expect(b"\1")
            c.sendall(bytes(4))
            expect(b"\1")
            fmt = struct.pack(">BBBBHHHBBBxxx", 32, 24, 0, 1, 255, 255, 255, 0, 8, 16)
            c.sendall(struct.pack(">HH", W, H) + fmt + struct.pack(">I", 4) + b"test")
            expect(bytes(4) + fmt)
            expect(struct.pack(">BBH6i", 2, 0, 6, 16, 1, 0, -223, -308, -224))
            request(0)
            c.sendall(patch(W, H, 0))
            request()
            assert result()
            a, g, t = cpu(p.pid), time.process_time(), time.monotonic()
            call("wait_for_change", timeout_ms=timeout, settle_ms=300)
            time.sleep(.11)
            times = []
            for packet in packets:
                if case == "slow":
                    c.sendall(packet[:8192])
                    time.sleep(.16)
                    packet = packet[8192:]
                times.append((time.monotonic()-t)*1000)
                c.sendall(packet)
                request()
            msg = result()
            wall = (time.monotonic()-t)*1000
            if quiet:
                assert msg == f"no change within {timeout} ms" and abs(wall-timeout) < 80, msg
            else:
                assert "settled after" in msg, msg
                first, last = int(msg.split()[2]), int(msg.split()[7])
                assert abs(first-times[0]) < 80 and abs(last-times[count-1]) < 80, (msg, times)
                assert 295 <= wall-last <= 380, (msg, wall)
            print(rep, binary, case, round(cpu(p.pid)-a, 3), round(wall, 2),
                  round((time.process_time()-g)*1000, 2), len(times), msg, flush=True)
            p.stdin.close()
            assert p.wait(timeout=5) == 0
            c.close()


for case in "top bottom static burst large skipped identical slow zrle".split():
    for rep in range(6):
        for binary in sys.argv[1:]:
            trial(binary, case, rep)

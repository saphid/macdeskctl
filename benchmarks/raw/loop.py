"""Synthetic macOS RFB server. Run with the two release binary paths."""
import base64
import ctypes
import hashlib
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
scale = (ctypes.c_uint32 * 2)()
assert lib.mach_timebase_info(ctypes.byref(scale)) == 0


def cpu(pid):
    usage = (ctypes.c_uint64 * 128)()
    assert lib.proc_pid_rusage(pid, 2, ctypes.byref(usage)) == 0
    return (usage[2] + usage[3]) * scale[0] / scale[1] / 1e6


def frame(mode, seed, encoder):
    # Same two alternating tiled desktops in all three transports.
    tiles = []
    bands = []
    for y in range(0, H, 64):
        row = []
        for x in range(0, W, 64):
            color = bytes([(seed + x // 16) % 256, y // 10, (x + y) % 251])
            tiles.append(b'\x01' + color)
            row.append((color + b'\x75') * 64)
        bands.append(b''.join(row) * min(64, H-y))
    if mode == 'zrle':
        data = encoder.compress(b''.join(tiles)) + encoder.flush(zlib.Z_SYNC_FLUSH)
        return struct.pack('>BBHHHHHiI', 0, 0, 1, 0, 0, W, H, 16, len(data)) + data
    if mode == 'raw':
        return struct.pack('>BBHHHHHi', 0, 0, 1, 0, 0, W, H, 0) + b''.join(bands)
    parts = []
    for y, band in enumerate(bands):
        height = len(band) // (4*W)
        for x in range(0, W, 127):
            width = min(127, W-x)
            parts.append(struct.pack('>HHHHi', x, y*64, width, height, 0))
            parts.append(b''.join(band[i:i+4*width] for i in range(4*x, len(band), 4*W)))
    return struct.pack('>BBH', 0, 0, len(parts)//2) + b''.join(parts)


def rpc(p, method, params, ident=None):
    msg = dict(jsonrpc='2.0', method=method, params=params)
    if ident:
        msg['id'] = ident
    p.stdin.write(json.dumps(msg).encode() + b'\n')
    p.stdin.flush()


def response(p, ident):
    assert select.select([p.stdout], [], [], 10)[0]
    msg = json.loads(p.stdout.readline())
    assert msg['id'] == ident and not msg['result'].get('isError')
    return msg['result']


def handshake(c):
    def expect(data):
        assert c.recv(len(data), socket.MSG_WAITALL) == data

    c.settimeout(10)
    version = b'RFB 003.008\n'
    c.sendall(version)
    expect(version)
    c.sendall(b'\1\1')
    expect(b'\1')
    c.sendall(bytes(4))
    expect(b'\1')
    fmt = struct.pack('>BBBBHHHBBBxxx', 32, 24, 0, 1, 255, 255, 255, 0, 8, 16)
    c.sendall(struct.pack('>HH', W, H) + fmt + struct.pack('>I', 4) + b'test')
    expect(bytes(4) + fmt)
    expect(struct.pack('>BBH6i', 2, 0, 6, 16, 1, 0, -223, -308, -224))
    expect(struct.pack('>BBHHHH', 3, 0, 0, 0, W, H))
    return lambda: expect(struct.pack('>BBHHHH', 3, 1, 0, 0, W, H))


def measure(binary, packets):
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        listener.listen()
        listener.settimeout(10)
        cmd = [binary, '--host', '127.0.0.1', '--port', str(listener.getsockname()[1]),
               '--view-only', '--max-edge', str(W)]
        with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env={}) as p:
            try:
                rpc(p, 'initialize', dict(protocolVersion='2025-06-18', capabilities={},
                                          clientInfo=dict(name='bench', version='1')), 1)
                response(p, 1)
                rpc(p, 'notifications/initialized', {})
                shot = dict(name='screenshot', arguments={})
                start = time.monotonic()
                rpc(p, 'tools/call', shot, 2)
                with listener.accept()[0] as c:
                    request = handshake(c)
                    c.sendall(packets[0])
                    first = response(p, 2)
                    cold = 1000 * (time.monotonic() - start)
                    request()
                    before = cpu(p.pid)
                    generator = time.process_time()
                    start = time.monotonic()
                    for packet in packets[1:]:
                        c.sendall(packet)
                        request()
                    n = len(packets) - 1
                    wall = 1000 * (time.monotonic() - start) / n
                    server = 1000 * (time.process_time() - generator) / n
                    client = (cpu(p.pid) - before) / n
                    rpc(p, 'tools/call', shot, 3)
                    last = response(p, 3)
                    p.stdin.close()
                    assert p.wait(timeout=10) == 0
            finally:
                if p.poll() is None:
                    p.kill()
    hashes = []
    for result in (first, last):
        image = next(item for item in result['content'] if item['type'] == 'image')
        png = base64.b64decode(image['data'], validate=True)
        assert png[:8] == b'\x89PNG\r\n\x1a\n' and struct.unpack('>II', png[16:24]) == (W, H)
        hashes.append(hashlib.sha256(png).digest())
    assert hashes[0] != hashes[1]
    return hashes, (client, wall, server, cold)


if __name__ == '__main__':
    assert len(sys.argv) == 3 and __debug__
    reference = None
    print('mode,rep,side,cpu_ms,interval_ms,server_ms,cold_shot_ms')
    for mode in ('raw', 'fragmented', 'zrle'):
        encoder = zlib.compressobj(1)
        pair = [frame(mode, seed, encoder) for seed in (8, 64)]
        packets = pair * 3 if mode != 'zrle' else pair + [
            frame(mode, seed, encoder) for seed in (8, 64, 8, 64)]
        for rep in range(7):
            for side in (rep % 2, 1 - rep % 2):
                hashes, values = measure(sys.argv[1 + side], packets)
                reference = reference or hashes
                assert hashes == reference
                print(mode, rep, 'AB'[side], *(round(v, 3) for v in values), sep=',', flush=True)

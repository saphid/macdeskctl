"""Sample CPU between the three barriers per frame in micro.rs."""
import subprocess
import sys
from loop import cpu


def mark(p):
    assert p.stdout.read(1) == b'.'
    value = cpu(p.pid)
    p.stdin.write(b'.')
    p.stdin.flush()
    return value


print('rects,rep,side,read_ms,apply_ms,total_ms')
with subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
    try:
        for rects in (1, 527):
            for rep in range(7):
                for side in ('AB' if rep % 2 == 0 else 'BA'):
                    samples = [(mark(proc), mark(proc), mark(proc)) for _ in range(4)]
                    read = sum(b-a for a, b, c in samples[1:]) / 3
                    apply = sum(c-b for a, b, c in samples[1:]) / 3
                    print(rects, rep, side, read, apply, read+apply, sep=',')
        assert proc.wait(timeout=5) == 0
    finally:
        if proc.poll() is None:
            proc.kill()

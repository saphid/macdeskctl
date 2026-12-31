"""Run this test under xvfb-run using a disposable display only."""

import json
import os
import signal
import subprocess as sp
import sys
import time
from pathlib import Path

signal.alarm(60)
display = os.environ["DISPLAY"]
if display != os.environ["MACDESKCTL_TEST_DISPLAY"] or int(display[1:]) < 451:
    raise SystemExit("Isolated Xvfb only")
os.environ["T3OS_DISPLAY"] = display
server = sp.Popen(
    [sys.executable, str(Path(__file__).with_name("desktop.py")), "--linux-only"],
    stdin=sp.PIPE,
    stdout=sp.PIPE,
    text=True,
)


def send(rid, name, **args):
    print(
        json.dumps(
            {"jsonrpc": "2.0", "id": rid, "method": "tools/call", "params": {"name": name, "arguments": args}}
        ),
        file=server.stdin,
        flush=True,
    )


def read(rid):
    reply = json.loads(server.stdout.readline())
    assert reply["id"] == rid, reply["id"]
    assert not reply["result"].get("isError"), reply["result"]["content"][0]["text"][:120]
    return reply["result"]["content"]


window = None
try:
    send(1, "screen_info")
    read(1)
    send(2, "wait_for_change", timeout_ms=4000, settle_ms=100)
    time.sleep(0.6)
    window = sp.Popen(
        [
            "xterm",
            "-geometry",
            "30x4+60+70",
            "-fa",
            "DejaVu Sans Mono",
            "-fs",
            "28",
            "-bg",
            "white",
            "-fg",
            "black",
            "-e",
            "sh",
            "-c",
            "printf 'Orbit Test 729\\n'; sleep 35",
        ]
    )
    assert "changed and settled" in read(2)[0]["text"]
    send(3, "screenshot", region={"x": 45, "y": 50, "width": 410, "height": 160})
    crop = read(3)
    assert crop[0]["type"] == "image" and "45, 50" in crop[1]["text"]
    send(4, "wait_text", text="Orbit", timeout_ms=3000)
    hits = json.loads(read(4)[0]["text"])
    assert len(hits) == 1 and 60 < hits[0]["x"] < 450
    send(5, "click_text", text="Orbit Test 729")
    read(5)
    send(6, "key_down", key="Shift_L")
    read(6)
    send(7, "key_up", key="Shift_L")
    read(7)
    send(8, "pointer", x=150, y=140, mask=0)
    read(8)
    send(9, "pointer", x=150, y=140, mask=1)
    read(9)
    send(10, "pointer", x=170, y=140, mask=0)
    read(10)
    send(11, "scroll", x=180, y=110, direction="down", amount=1)
    read(11)
    send(12, "wait_gone", text="__unmatched_sentinel_5195__", timeout_ms=None)
    assert json.loads(read(12)[0]["text"]) == []
    print("X11 crop, waits, OCR click, key/button edges and scroll passed")
finally:
    if window:
        window.terminate()
    server.stdin.close()
    server.wait(timeout=5)

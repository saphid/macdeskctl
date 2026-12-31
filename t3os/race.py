"""Exercise overlapping MCP input only on an isolated test display."""

import json
import os
import signal
import subprocess as sp
import sys
import tempfile
import time
from pathlib import Path

adapter = Path(__file__).resolve().with_name("desktop.py")
workspace = tempfile.TemporaryDirectory()
os.chdir(workspace.name)
signal.alarm(15)
os.environ["T3OS_DISPLAY"] = os.environ["DISPLAY"]
if os.environ.get("MACDESKCTL_TEST_DISPLAY") != os.environ["DISPLAY"] or int(os.environ["DISPLAY"][1:]) < 451:
    sys.exit("Run under a fresh xvfb-run as described in README.md")
wm = sp.Popen(["openbox"], stdout=sp.DEVNULL, stderr=sp.DEVNULL)
time.sleep(0.4)
p = sp.Popen(
    [sys.executable, str(adapter), "--linux-only"],
    stdin=sp.PIPE,
    stdout=sp.PIPE,
    text=True,
)


def send(i, tool, **args):
    print(
        json.dumps(
            {
                "jsonrpc": "2.0",
                "id": i,
                "method": "tools/call",
                "params": {"name": tool, "arguments": args},
            }
        ),
        file=p.stdin,
        flush=True,
    )


def recv():
    r = json.loads(p.stdout.readline())
    return (r["id"], r["result"]["content"][0]["text"][:60])


send(0, "screen_info")
print(recv())
ts = [
    sp.Popen(
        [
            "xterm",
            "-fa",
            "monospace",
            "-geometry",
            f"50x12+{x}+60",
            "-e",
            "sh",
            "-c",
            f"stty raw -echo;cat > {name}",
        ]
    )
    for x, name in [(40, "a"), (720, "b")]
]
try:
    time.sleep(0.7)
    send(1, "click", x=120, y=130)
    print(recv())
    send(2, "type_text", text="x" * 200)
    for i in range(150):
        if os.path.exists("a") and os.path.getsize("a") >= 5:
            break
        time.sleep(0.01)
    assert os.path.getsize("a") >= 5
    send(3, "click", x=820, y=130)
    replies = dict([recv(), recv()])
    assert "busy" in replies[3] and replies[2] == "ok", replies
    time.sleep(0.15)
    print("typed in first and second:", os.path.getsize("a"), os.path.getsize("b"))
    assert os.path.getsize("a") == 200 and os.path.getsize("b") == 0
finally:
    for proc in [*ts, p, wm]:
        proc.terminate()
        proc.wait(timeout=4)

"""Run on T3OS under a fresh xvfb-run display. Pass a Mac profile to test read-only routing."""

import base64
import itertools
import json
import os
import signal
import subprocess as sp
import sys
import tempfile
import time
from pathlib import Path

signal.alarm(110)
target = sys.argv[1] if len(sys.argv) > 1 else None
desktop = Path(__file__).with_name("desktop.py").resolve()
display = os.environ["DISPLAY"]
assert display == os.environ["MACDESKCTL_TEST_DISPLAY"] and display != ":99"
sequence = itertools.count(1)


def request(method, params):
    rid = next(sequence)
    print(
        json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params}),
        file=server.stdin,
        flush=True,
    )
    reply = json.loads(server.stdout.readline())
    assert reply["id"] == rid, rid
    return reply["result"]


def call(name, **args):
    if target:
        args.setdefault("host", "linux")
    reply = request("tools/call", {"name": name, "arguments": args})
    assert not reply.get("isError"), (name, reply["content"][0]["text"][:120])
    return reply["content"]


def screenshot(**kwargs):
    blocks = call("screenshot", **kwargs)
    assert base64.b64decode(blocks[0]["data"]).startswith(b"\x89PNG")


with tempfile.TemporaryDirectory() as work:
    os.chdir(work)
    env = dict(os.environ, T3OS_DISPLAY=display)
    wm = sp.Popen(["openbox"], stdout=sp.DEVNULL, stderr=sp.DEVNULL)
    server = sp.Popen(
        [sys.executable, str(desktop), *(["--mac", target] if target else ["--linux-only"])],
        stdin=sp.PIPE,
        stdout=sp.PIPE,
        text=True,
        env=env,
    )
    try:
        request("initialize", {"protocolVersion": "2025-06-18"})
        tools = request("tools/list", {})["tools"]
        print(
            "tools",
            len(tools),
            "Mac options",
            sum("host" in t["inputSchema"]["properties"] for t in tools),
            flush=True,
        )
        assert display in call("screen_info")[0]["text"]
        call(
            "launch",
            command="xterm -title MacdeskctlFixture -geometry 70x15+60+60 -e sh -c 'read value; echo \"$value\" > answer'",
        )
        for _ in range(50):
            if "MacdeskctlFixture" in call("windows")[0]["text"]:
                break
            time.sleep(0.1)
        else:
            raise AssertionError("fixture did not appear")
        screenshot()
        call("click", x=150, y=150)
        call("type_text", text="Alpha123!")
        call("key", keys="Return")
        for _ in range(30):
            if Path("answer").exists():
                break
            time.sleep(0.1)
        assert Path("answer").read_text().strip() == "Alpha123!"
        print(
            "isolated Linux launch, windows, screenshot, click, typing, Return OK",
            flush=True,
        )
        for name, args in [
            ("launch", {"command": "touch wrong"}),
            ("open_url", {"url": "about:blank"}),
            ("windows", {}),
            ("click", {"x": 1, "y": 1}),
        ]:
            host = "unknown" if name == "click" else target or "studio"
            reply = request("tools/call", {"name": name, "arguments": dict(host=host, **args)})
            assert reply.get("isError") and not Path("wrong").exists()
        if target:
            call("wait", host=target, seconds=0.05)
            screenshot(host=target)
            info = call("screen_info", host=target)[0]["text"]
            assert "Apple login (30)" in info
            print("Mac PNG and desktop identity OK", flush=True)
        assert display in call("screen_info")[0]["text"]
        screenshot()
        print("original Linux display still active", flush=True)
    finally:
        server.stdin.close()
        try:
            server.wait(timeout=7)
        finally:
            wm.terminate()
            wm.wait(timeout=5)

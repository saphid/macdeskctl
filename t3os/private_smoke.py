"""Check a cold private screen, first-use crop, waits and isolation. No user desktop input."""

import base64
import json
import os
import signal
import socket
import subprocess
import sys
import uuid
from pathlib import Path

signal.alarm(65)
key = "desktop-check-" + uuid.uuid4().hex
cmd = [sys.executable, str(Path.home() / ".local/share/macdeskctl/t3os/desktop.py"), "--linux-only"]
with subprocess.Popen(
    cmd,
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    text=True,
    env={
        k: v for k, v in os.environ.items() if k not in ("T3OS_DISPLAY", "DISPLAY", "CLAUDE_CODE_SESSION_ID")
    },
) as proc:

    def tool(i, name, args):
        params = {"name": name, "arguments": args, "_meta": {"threadId": key}}
        print(
            json.dumps({"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": params}),
            file=proc.stdin,
            flush=True,
        )
        return json.loads(proc.stdout.readline())["result"]

    try:
        result = tool(1, "screenshot", {"region": {"x": 10, "y": 10, "width": 160, "height": 80}})
        assert base64.b64decode(result["content"][0]["data"]).startswith(bytes.fromhex("89504e47"))
        assert "Private screen" in tool(2, "screen_info", None)["content"][0]["text"]
        assert not tool(3, "wait_for_change", {"timeout_ms": 250, "settle_ms": None, "region": None}).get(
            "isError"
        )
        assert not tool(4, "screenshot", {"region": None}).get("isError")
        assert tool(5, "screen_info", {"host": "studio"}).get("isError")
        print(socket.gethostname(), "private cold crop, wait, full frame and host isolation passed")
    finally:
        proc.stdin.close()
        proc.wait(timeout=5)

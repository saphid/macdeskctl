"""Explicit, read-only integration check for a trusted network. No screen data is saved."""
import base64
import json
import os
import socket
from itertools import count
import subprocess as sp
import sys
import time

ids = count(1)
binary = os.environ.get("MACDESKCTL_BIN", "macdeskctl")


def cli(*args):
    return sp.check_output([binary, *args], timeout=85)


def rpc(method, params, seq):
    request = dict(jsonrpc="2.0", method=method, params=params)
    if seq:
        seq = next(ids)
        request["id"] = seq
    print(json.dumps(request), file=proc.stdin, flush=True)
    if seq:
        reply = json.loads(proc.stdout.readline())
        assert reply["id"] == seq and "result" in reply, method
        result = reply["result"]
        if result.get("isError"):
            raise RuntimeError(result["content"][0]["text"])
        return result


def check(host):
    start = time.monotonic()
    status = cli(host, "status").decode()
    assert "Apple login (30)" in status
    if host in ("corebook","relaybook","forgebook"):
        assert f'desktop: "{host}"' in status
    connected = time.monotonic()
    assert host in json.loads(cli("sessions"))
    info = rpc("tools/call", dict(name="screen_info", arguments=dict(host=host)), 3)
    def metadata(text):
        return [line for line in text.splitlines() if not line.startswith("frame: ")]
    assert metadata(info["content"][0]["text"]) == metadata(status)
    shot = rpc("tools/call", dict(name="screenshot", arguments=dict(host=host)), 4)
    ready=rpc("tools/call",dict(name="screen_info",arguments=dict(host=host)),6)
    assert "frame: ready" in ready["content"][0]["text"]
    assert base64.b64decode(shot["content"][0]["data"]).startswith(b"\x89PNG")
    assert host in json.loads(cli("sessions"))
    print(socket.gethostname(),host, "CLI + MCP OK", round(connected-start, 2), "s to status", flush=True)
    rpc("tools/call", dict(name="disconnect", arguments=dict(host=host)), 5)


with sp.Popen([binary, "mcp"], stdin=sp.PIPE, stdout=sp.PIPE, text=True) as proc:
    rpc("initialize", dict(protocolVersion="2025-06-18", capabilities={},
                           clientInfo=dict(name="live", version="1")), 1)
    rpc("notifications/initialized", {}, None)
    tools = rpc("tools/list", {}, 2)["tools"]
    assert len(tools) == len({t["name"] for t in tools}) == 20
    for host in sys.argv[1:]:
        check(host)
    proc.stdin.close()
    assert proc.wait(timeout=5) == 0

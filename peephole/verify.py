"""Test the calling Mac against selected targets. No screenshots are saved."""
import base64
import json
import struct
import subprocess as sp
import sys
import threading
from pathlib import Path

BOOKS = ("forgebook", "relaybook", "corebook")


def rpc(cmd, messages, timeout=55, env=None):
    replies = {}
    with sp.Popen(cmd, env=env, text=True, stdin=sp.PIPE, stdout=sp.PIPE) as proc:
        timer = threading.Timer(timeout, proc.kill)
        timer.start()
        try:
            for request in messages:
                print(json.dumps(dict(jsonrpc="2.0", **request)), file=proc.stdin, flush=True)
                if "id" not in request:
                    continue
                while True:
                    line = proc.stdout.readline()
                    if not line:
                        raise RuntimeError("MCP client disconnected or timed out")
                    response = json.loads(line)
                    if response.get("id") == request["id"]:
                        if "error" in response:
                            raise RuntimeError("MCP request failed: " + request["method"])
                        replies[request["id"]] = response["result"]
                        break
            proc.stdin.close()
            if proc.wait(timeout=5):
                raise RuntimeError("MCP launcher exited unsuccessfully")
        finally:
            timer.cancel()
            if proc.poll() is None:
                proc.kill()
    return replies


def test(target):
    source = sp.check_output(["/bin/hostname", "-s"], text=True).strip()
    cmd = [str(Path.home()/".local/bin/peephole-book"), target]
    messages = [
        dict(id=1, method="initialize", params=dict(protocolVersion="2025-06-18",
             capabilities={}, clientInfo=dict(name="fleet-check", version="1"))),
        dict(method="notifications/initialized"),
        dict(id=2, method="tools/list", params={}),
        dict(id=3, method="tools/call", params=dict(name="screenshot", arguments={})),
        dict(id=4, method="tools/call", params=dict(name="screen_info", arguments={})),
    ]
    replies = rpc(cmd, messages)
    names = {t["name"] for t in replies[2]["tools"]}
    assert {"screenshot", "click", "key", "wait_for_change"} <= names
    if replies[3].get("isError"):
        raise RuntimeError(replies[3]["content"][0]["text"][:150])
    png = base64.b64decode(next(c["data"] for c in replies[3]["content"] if c["type"] == "image"))
    assert png.startswith(b"\x89PNG") and not replies[4].get("isError")
    info = replies[4]["content"][0]["text"]
    assert f'desktop: "{target}"' in info and "Apple login (30)" in info and "input: enabled" in info
    print(source, target, len(names), struct.unpack(">II", png[16:24]), "OK", flush=True)


if __name__ == "__main__":
    for target in sys.argv[1:] or BOOKS:
        test(target)

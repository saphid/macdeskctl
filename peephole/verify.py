"""Test the calling Mac against selected targets. No screenshots are saved."""
import base64
import json
import struct
import subprocess as sp
import sys
from pathlib import Path

BOOKS = ("forgebook", "relaybook", "corebook")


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
    data = "".join(json.dumps(dict(jsonrpc="2.0", **m))+"\n" for m in messages)
    result = sp.run(cmd, input=data, text=True, stdout=sp.PIPE, timeout=55, check=True)
    replies = {r["id"]: r["result"] for r in map(json.loads, result.stdout.splitlines()) if "id" in r}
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

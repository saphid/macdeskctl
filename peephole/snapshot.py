"""Generate discovery results from the exact release being staged."""
import json
import subprocess
import sys


def snapshot(binary, version="2025-11-25"):
    messages = [
        dict(id=1, method="initialize", params=dict(protocolVersion=version,
             capabilities={}, clientInfo=dict(name="bookscreen", version="1"))),
        dict(method="notifications/initialized"),
        dict(id=2, method="tools/list"),
        dict(id=3, method="ping"),
    ]
    data = "".join(json.dumps(dict(jsonrpc="2.0", **m))+"\n" for m in messages)
    result = subprocess.run([binary, "--host", "127.0.0.1", "--port", "1"],
                            input=data, text=True, capture_output=True, env={},
                            timeout=10, check=True)
    replies = {r["id"]: r["result"] for r in map(json.loads, result.stdout.splitlines())}
    if len(replies[2]["tools"]) != 9 or replies[1]["protocolVersion"] != version:
        raise ValueError("Unexpected Peephole discovery response")
    return dict(initialize=replies[1], ping=replies[3], **{"tools/list": replies[2]})


if __name__ == "__main__":
    print(json.dumps(snapshot(sys.argv[1]), separators=(",", ":")))

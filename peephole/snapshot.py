"""Generate discovery results from the exact release being staged."""
import json
import subprocess
import sys
from pathlib import Path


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


def generate(binary, manifest):
    import doctor
    release = json.loads(manifest.read_text())
    if release != doctor.release():
        raise ValueError("Staged release changed in transit")
    path = manifest.with_name("discovery.json")
    path.write_text(json.dumps(snapshot(binary), separators=(",", ":")))
    release["files"].update(doctor.hashes({path.name: path}))
    manifest.write_text(json.dumps(release, sort_keys=True))


if __name__ == "__main__":
    generate(sys.argv[1], Path(sys.argv[2]))

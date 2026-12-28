"""Local Screen Sharing login cache, scoped to three 1Password items."""
import base64
import json
import subprocess as sp

SERVICE = "peephole-screen-sharing-v1"
SECURITY = "/usr/bin/security"


def read(item):
    result = sp.run([SECURITY, "find-generic-password", "-s", SERVICE, "-a", item, "-w"],
                    stdout=sp.PIPE, stderr=sp.DEVNULL, timeout=5)
    if result.returncode:
        return None
    return json.loads(base64.b64decode(result.stdout.strip(), validate=True))


def save(item, login):
    # security's interactive mode keeps the value off the process command line.
    data = base64.b64encode(json.dumps(login).encode())
    cmd = f"add-generic-password -s {SERVICE} -a {item} -w ".encode() + data + b"\n"
    sp.run([SECURITY, "-i"], input=cmd, stdout=sp.DEVNULL, stderr=sp.DEVNULL, timeout=8)
    if read(item) != login:
        raise RuntimeError("Keychain save failed")

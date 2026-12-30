"""Staged launcher tests. Empty home, same-host only, no configured login."""
import contextlib
import json
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "peephole"
SHIM = SOURCE / "discovery/target/release/discovery"
BINARY = Path.home() / ".local/share/peephole/peephole"
LOCAL = sp.check_output(["/bin/hostname", "-s"], text=True).strip()
sys.path.insert(0, str(SOURCE))
from snapshot import snapshot


def frames(*messages):
    return b"".join(json.dumps(dict(jsonrpc="2.0", **m)).encode()+b"\n" for m in messages)


def discovery(version="2025-06-18"):
    return frames(
        dict(id="start", method="initialize", params=dict(protocolVersion=version,
             capabilities={}, clientInfo=dict(name="test", version="1"))),
        dict(method="notifications/initialized"),
        dict(id=0, method="tools/list", params={}),
        dict(id="ping", method="ping"))


CALL = frames(dict(id=3, method="tools/call", params=dict(name="screen_info", arguments={})))
LIST = frames(dict(id=4, method="tools/list"))


def stage(home, old=False):
    root = home / ".local/share/peephole"
    root.mkdir(parents=True)
    (root / "peephole").symlink_to(BINARY)
    cmd = home / ".local/bin/peephole-book"
    cmd.parent.mkdir()
    for path in ["book_config.py", "peephole/launch.py", "peephole/keychain.py",
                 "peephole/peephole-book"]:
        dest = cmd if path.endswith("peephole-book") else root / Path(path).name
        if old:
            dest.write_bytes(sp.check_output(["git", "show", "82c1689:"+path], cwd=ROOT))
        else:
            shutil.copyfile(SHIM if dest == cmd else ROOT / path, dest)
    cmd.chmod(0o700)
    if not old:
        (root / "discovery.json").write_text(json.dumps(snapshot(BINARY)))
    return [cmd, LOCAL]


@contextlib.contextmanager
def staged(old=False):
    if LOCAL not in ("forgebook", "corebook", "relaybook"):
        raise RuntimeError("requires a Book")
    with tempfile.TemporaryDirectory(dir=ROOT) as tmp:
        yield stage(Path(tmp), old), {"HOME": tmp}


@unittest.skipUnless(BINARY.is_file() and SHIM.is_file(), "build discovery release on a Book")
class Discovery(unittest.TestCase):
    def test_native_only(self):
        with staged() as (cmd, env):
            root = Path(env["HOME"]) / ".local/share/peephole"
            (root / "launch.py").unlink()
            (root / "peephole").unlink()
            data = discovery() + frames(dict(id="next", method="tools/list",
                params={"_meta": {"progressToken": 1}, "cursor": "next"}))
            result = sp.run(cmd, env=env, input=data, capture_output=True, timeout=5, check=True)
            replies = list(map(json.loads, result.stdout.splitlines()))
            self.assertEqual([r["id"] for r in replies], ["start", 0, "ping", "next"])
            self.assertEqual(replies[1]["result"], replies[3]["result"])
            self.assertEqual(len(replies[1]["result"]["tools"]), 9)
            self.assertIn(b"doctor", sp.check_output([cmd[0], "--help"], env=env))
            self.assertEqual(sp.run([cmd[0], "other"], env=env, capture_output=True).returncode, 2)

    def test_parity(self):
        with staged() as (cmd, env):
            for v in ("2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25", "future"):
                data = discovery(v) + frames(dict(id=5, method="unknown")) + LIST
                def run(argv, environment):
                    result = sp.run(argv, env=environment, input=data, capture_output=True,
                                    timeout=15, check=True)
                    replies = list(map(json.loads, result.stdout.splitlines()))
                    self.assertEqual(len(replies), 5)
                    return {r["id"]: r for r in replies}
                self.assertEqual(run(cmd, env), run([BINARY, "--host", "127.0.0.1",
                                                     "--port", "1"], {}))

    def test_pipelined_failure(self):
        with staged() as (cmd, env):
            # Exercise a prefix larger than a pipe and read-ahead into a partial frame.
            data = discovery() + CALL.replace(b'"arguments": {}',
                b'"arguments": {"padding":"' + b'x'*200000 + b'"}') + LIST + b' '*20000 + CALL
            result = sp.run(cmd, env=env, input=data, capture_output=True, timeout=15, check=True)
            replies = list(map(json.loads, result.stdout.splitlines()))
            self.assertEqual([r["id"] for r in replies], ["start", 0, "ping", 3, 4, 3])
            self.assertEqual(replies[1]["result"], replies[4]["result"])
            for r in (replies[3], replies[5]):
                self.assertTrue(r["result"]["isError"])
                self.assertIn("items.json", r["result"]["content"][0]["text"])

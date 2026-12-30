"""Staged launcher tests. Empty home, same-host only, no configured login."""
import contextlib
import json
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import threading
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
            dest.write_bytes(sp.check_output(["git", "show", "99128c1:"+path], cwd=ROOT))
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


def pipeline(side, data, count):
    # Closing stdin cancels pending requests. Keep it open through all replies.
    cmd, env = side
    with sp.Popen(cmd, env=env, stdin=sp.PIPE, stdout=sp.PIPE) as proc:
        timer = threading.Timer(15, proc.kill)
        timer.start()
        try:
            proc.stdin.write(data)
            proc.stdin.flush()
            replies = [json.loads(proc.stdout.readline()) for _ in range(count)]
            proc.stdin.close()
            if proc.wait(timeout=5) or proc.stdout.read():
                raise AssertionError("Launcher failed or emitted extra responses")
            return replies
        finally:
            timer.cancel()
            if proc.poll() is None:
                proc.kill()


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
        with staged() as candidate, staged(True) as base:
            for v in ("2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25", "future"):
                data = discovery(v) + frames(dict(id=5, method="unknown")) + LIST
                def run(side):
                    return {r["id"]: r for r in pipeline(side, data, 5)}
                self.assertEqual(run(candidate), run(base))

    def test_malformed_then_recover(self):
        with staged() as candidate:
            data = discovery() + b'{bad}\n' + frames(dict(id=6, method="tools/list", params=None)) + LIST
            replies = pipeline(candidate, data, 6)
            self.assertEqual([r["error"]["code"] for r in replies if "error" in r],
                             [-32700, -32602])
            self.assertEqual(replies[1]["result"], replies[-1]["result"])

    def test_pipelined_failure(self):
        with staged() as candidate:
            # Exercise a prefix larger than a pipe and read-ahead into a partial frame.
            data = discovery() + CALL.replace(b'"arguments": {}',
                b'"arguments": {"padding":"' + b'x'*200000 + b'"}') + LIST + b' '*20000 + CALL.replace(b'3', b'7')
            replies = pipeline(candidate, data, 6)
            self.assertEqual([r["id"] for r in replies], ["start", 0, "ping", 3, 4, 7])
            self.assertEqual(replies[1]["result"], replies[4]["result"])
            for r in (replies[3], replies[5]):
                self.assertTrue(r["result"]["isError"])
                self.assertIn("items.json", r["result"]["content"][0]["text"])

    def test_discovery_child_failure_after_native_handshake(self):
        with staged() as (cmd, env):
            binary = Path(env["HOME"]) / ".local/share/peephole/peephole"
            with sp.Popen(cmd, env=env, stdin=sp.PIPE, stdout=sp.PIPE) as proc:
                timer = threading.Timer(15, proc.kill)
                timer.start()
                try:
                    proc.stdin.write(discovery())
                    proc.stdin.flush()
                    initial = [json.loads(proc.stdout.readline()) for _ in range(3)]
                    binary.unlink()
                    proc.stdin.write(frames(dict(id=5, method="unknown")))
                    proc.stdin.flush()
                    self.assertEqual(json.loads(proc.stdout.readline())["error"]["code"], -32603)
                    binary.symlink_to(BINARY)
                    proc.stdin.write(LIST)
                    proc.stdin.flush()
                    self.assertEqual(json.loads(proc.stdout.readline())["result"], initial[1]["result"])
                finally:
                    timer.cancel()
                    proc.stdin.close()
                    proc.wait(timeout=5)

    def test_staged_manifest_and_snapshot_drift(self):
        with staged() as (cmd, env):
            home = Path(env["HOME"])
            root = home / ".local/share/peephole"
            for name in ("doctor.py", "verify.py", "seed", "snapshot.py", "routing.md", "SKILL.md"):
                shutil.copyfile(SOURCE / name, root / name)
            (root / "peephole-book").symlink_to(cmd[0])
            script = "import doctor,json; print(json.dumps(doctor.release()))"
            manifest = root / "installed.json"
            manifest.write_bytes(sp.check_output(["/usr/bin/python3", "-c", script], cwd=root, env=env))
            generate = ["/usr/bin/python3", "snapshot.py", "./peephole", "installed.json"]
            sp.run(generate, cwd=root, env=env, check=True, timeout=10)
            expected = json.loads(manifest.read_text())["files"]
            self.assertTrue(expected["discovery.json"])
            self.assertTrue(expected["launcher"])
            (root / "discovery.json").write_text("{}")
            result = sp.run([cmd[0], "doctor"], env=env, capture_output=True, text=True, timeout=10)
            self.assertIn("Changed or missing installed file: discovery.json", result.stderr)
            self.assertNotIn("Changed or missing installed file: launcher", result.stderr)

    def test_native_handoff_cancellation_and_eof(self):
        for disconnect in (False, True):
            with self.subTest(disconnect=disconnect), staged() as (cmd, env):
                # Replace only the server in the staged copy. A blocked synthetic
                # exchange reports its start and cannot finish until killed.
                script = Path(env["HOME"]) / ".local/share/peephole/launch.py"
                fixture = '''
class Fake:
    def __init__(self):
        self.stop = threading.Event()

    def kill(self):
        self.stop.set()

def server(target):
    return contextlib.nullcontext((Fake(), None))

def exchange(pair, request, send, replay=False, **kwargs):
    if replay:
        return
    send({"started": request["id"]})
    if not pair[0].stop.wait(5):
        raise AssertionError("Expected cancellation")
    raise BrokenPipeError()

'''
                marker = 'if __name__ == "__main__":'
                script.write_text(script.read_text().replace(marker, fixture + marker))
                with sp.Popen(cmd, env=env, stdin=sp.PIPE, stdout=sp.PIPE) as proc:
                    timer = threading.Timer(15, proc.kill)
                    timer.start()
                    try:
                        proc.stdin.write(discovery() + CALL)
                        proc.stdin.flush()
                        for _ in range(3):
                            self.assertIn("result", json.loads(proc.stdout.readline()))
                        self.assertEqual(json.loads(proc.stdout.readline()), {"started": 3})
                        proc.stdin.write(CALL.replace(b'3', b'7'))
                        if not disconnect:
                            proc.stdin.write(frames(
                                dict(method="notifications/cancelled", params=dict(requestId=7)),
                                dict(method="notifications/cancelled", params=dict(requestId=3)),
                                dict(method="ping", id=8)))
                            proc.stdin.flush()
                            self.assertEqual(json.loads(proc.stdout.readline())["id"], 8)
                        proc.stdin.close()
                        self.assertEqual(proc.stdout.read(), b"")
                        self.assertEqual(proc.wait(timeout=5), 0)
                    finally:
                        timer.cancel()
                        if proc.poll() is None:
                            proc.kill()

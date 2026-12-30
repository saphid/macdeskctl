import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "peephole"))
import launch


class Session(unittest.TestCase):
    def test_discovery_then_failure_then_recovery(self):
        calls = []
        opened = []

        @contextlib.contextmanager
        def server(target=None):
            opened.append(target)
            yield target

        def exchange(target, line, emit=True):
            request = json.loads(line)
            if request["method"] == "tools/call":
                calls.append(request["id"])
                if request["id"] == 2:
                    raise BrokenPipeError("sensitive diagnostic")

        requests = [{"method": "initialize", "id": 0},
                    {"method": "notifications/initialized"},
                    {"method": "tools/list", "id": 1},
                    {"method": "tools/call", "id": 2},
                    {"method": "tools/call", "id": 3}]
        stream = io.TextIOWrapper(io.BytesIO(
            "".join(json.dumps(r)+"\n" for r in requests).encode()))
        output = io.StringIO()
        with patch.object(launch, "server", server), patch.object(launch, "exchange", exchange), \
                patch.object(launch, "LOCAL", "corebook"), patch.object(sys, "stdin", stream), \
                contextlib.redirect_stdout(output):
            launch.main("relaybook")
        self.assertEqual(calls, [2, 3])
        self.assertEqual(opened, [None, "relaybook", None, "relaybook"])
        self.assertNotIn("sensitive diagnostic", output.getvalue())
        self.assertTrue(json.loads(output.getvalue())["result"]["isError"])

    def test_first_call_after_handoff(self):
        replay = [b'{"method":"initialize","id":0}\n', b'{"method":"notifications/initialized"}\n']
        action = b'{"method":"tools/call","id":1}\n'
        with patch.object(launch, "LOCAL", "corebook"), patch.object(launch, "server") as server, \
                patch.object(launch, "exchange") as exchange:
            launch.main("relaybook", (replay, [action]))
        server.assert_called_once_with("relaybook")
        self.assertEqual([(c.args[1], c.kwargs.get("emit", True)) for c in exchange.call_args_list],
                         [(replay[0], False), (replay[1], False), (action, True)])

    def test_vault_refusal_does_not_fall_back(self):
        with patch.object(launch, "LOCAL", "corebook"), \
                patch.object(launch, "configured_items", return_value={"relaybook": "a"*26}), \
                patch.object(launch.keychain, "read") as cache, \
                patch.object(launch.sp, "run") as run, patch.dict(launch.os.environ, {}, clear=True):
            run.return_value = subprocess.CompletedProcess([], 1, b"", b"denied")
            with self.assertRaises(subprocess.CalledProcessError):
                launch.read_login("relaybook")
            cache.assert_not_called()
            run.return_value = subprocess.CompletedProcess([], 255, b"", b"Connection refused")
            cache.return_value = ["example", "fixture"]
            self.assertEqual(launch.read_login("relaybook"), cache.return_value)

    def test_discovery_with_no_config_or_login(self):
        import tempfile
        from pathlib import Path
        from shutil import copyfile
        binary = Path.home() / ".local/share/peephole/peephole"
        if not binary.is_file() or launch.LOCAL not in launch.BOOKS:
            self.skipTest("requires a Book with the real Peephole binary")
        messages = [
            {"id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18",
                "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}},
            {"method": "notifications/initialized"},
            {"id": 2, "method": "tools/list"},
            {"id": 3, "method": "tools/call", "params": {"name": "screenshot", "arguments": {}}},
            {"id": 4, "method": "tools/list"},
        ]
        with tempfile.TemporaryDirectory() as home:
            target = Path(home) / ".local/share/peephole"
            target.mkdir(parents=True)
            (target / "peephole").symlink_to(binary)
            for module in (Path(launch.__file__), Path(launch.keychain.__file__),
                           Path(__file__).resolve().parents[1] / "book_config.py"):
                copyfile(module, target / module.name)
            result = subprocess.run([sys.executable, str(target / "launch.py"), launch.LOCAL],
                env={"HOME": home}, text=True, capture_output=True, timeout=10, check=True,
                input="".join(json.dumps(dict(jsonrpc="2.0", **m))+"\n" for m in messages))
        replies = {r["id"]: r["result"] for r in map(json.loads, result.stdout.splitlines()) if "id" in r}
        self.assertEqual(len(replies[2]["tools"]), 9)
        self.assertTrue(replies[3]["isError"])
        self.assertIn("items.json", replies[3]["content"][0]["text"])
        self.assertEqual(replies[2], replies[4])

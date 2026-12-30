import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import threading
import unittest
from unittest.mock import Mock
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "peephole"))
import launch
import verify


class Session(unittest.TestCase):
    def test_discovery_then_failure_then_recovery(self):
        calls = []
        opened = []

        @contextlib.contextmanager
        def server(target=None):
            opened.append(target)
            yield Mock(), None

        def exchange(pair, request, send, **kwargs):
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
            bridge = launch.Bridge("relaybook")
            for request in requests:
                bridge.accept(request)
            bridge.queue.put(None)
            bridge.run()
        self.assertEqual(calls, [2, 3])
        self.assertEqual(opened, [None, "relaybook", "relaybook"])
        self.assertNotIn("sensitive diagnostic", output.getvalue())
        self.assertTrue(json.loads(output.getvalue())["result"]["isError"])

    def test_first_call_after_handoff(self):
        replay = [dict(method="initialize", id=0), dict(method="notifications/initialized")]
        action = dict(method="tools/call", id=1)
        pair = Mock(), None
        bridge = launch.Bridge("relaybook")
        bridge.handshake = replay
        with patch.object(launch, "server", return_value=contextlib.nullcontext(pair)) as server, \
                patch.object(launch, "exchange", return_value=None) as exchange:
            bridge.accept(action)
            bridge.queue.put(None)
            bridge.run()
        server.assert_called_once_with("relaybook")
        self.assertEqual([(c.args[1], c.kwargs.get("replay", False)) for c in exchange.call_args_list],
                         [(replay[0], True), (replay[1], True), (action, False)])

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
            replies = verify.rpc([sys.executable, str(target / "launch.py"), launch.LOCAL],
                                 messages, timeout=10, env={"HOME": home})
        self.assertEqual(len(replies[2]["tools"]), 9)
        self.assertTrue(replies[3]["isError"])
        self.assertIn("items.json", replies[3]["content"][0]["text"])
        self.assertEqual(replies[2], replies[4])

    def test_cancel_queued_and_active_while_ping_is_responsive(self):
        bridge = launch.Bridge("corebook")
        started, stop = threading.Event(), threading.Event()
        calls, responses = [], []
        proc = Mock()
        proc.kill.side_effect = stop.set
        bridge.send = responses.append

        def hold(pair, request, send, **kwargs):
            calls.append(request["id"])
            started.set()
            if not stop.wait(3):
                raise AssertionError("Cancellation timed out")
            raise BrokenPipeError()

        with patch.object(launch, "server", return_value=contextlib.nullcontext((proc, None))), \
                patch.object(launch, "exchange", hold):
            worker = threading.Thread(target=bridge.run)
            worker.start()
            try:
                bridge.accept(dict(method="tools/call", id=1, params=dict(name="wait_for_change")))
                self.assertTrue(started.wait(2))
                bridge.accept(dict(method="tools/call", id=2, params=dict(name="click")))
                bridge.accept(dict(method="notifications/cancelled", params=dict(requestId=2)))
                bridge.accept(dict(method="ping", id=3))
                self.assertEqual(responses, [dict(id=3, result={}, jsonrpc="2.0")])
                bridge.accept(dict(method="notifications/cancelled", params=dict(requestId=1)))
                self.assertTrue(stop.wait(1))
            finally:
                bridge.queue.put(None)
                worker.join(4)
        self.assertFalse(worker.is_alive())
        self.assertEqual(calls, [1])
        self.assertEqual(len(responses), 1)

    def test_dead_tunnel_recovers_for_list_then_reconnect(self):
        bridge = launch.Bridge("corebook")
        bridge.pair = Mock(), Mock()
        bridge.connected = True
        replies = []
        bridge.send = replies.append
        with patch.object(launch, "server", side_effect=lambda *a: contextlib.nullcontext((Mock(), None))) as server, \
                patch.object(launch, "exchange", return_value={"result": {"tools": []}}):
            bridge.accept(dict(method="ping", id=1))
            bridge.accept(dict(method="tools/list", id=2))
            bridge.accept(dict(method="tools/call", id=3, params=dict(name="screenshot")))
            bridge.queue.put(None)
            bridge.run()
        self.assertEqual([c.args for c in server.call_args_list], [(None,), ("corebook",)])
        self.assertEqual(len(replies), 3)

    def test_eof_stops_active_wait_and_discards_queued_click(self):
        started, killed = threading.Event(), threading.Event()
        proc = Mock()
        proc.kill.side_effect = killed.set
        calls = []

        def hold(pair, request, send, **kwargs):
            calls.append(request["id"])
            started.set()
            killed.wait(3)
            raise BrokenPipeError()

        def lines():
            yield b'{"method":"tools/call","id":1,"params":{"name":"wait_for_change"}}\n'
            self.assertTrue(started.wait(2))
            yield b'{"method":"tools/call","id":2,"params":{"name":"click"}}\n'

        with patch.object(launch, "server", return_value=contextlib.nullcontext((proc, None))), \
                patch.object(launch, "exchange", hold), patch.object(sys, "stdin", Mock(buffer=lines())):
            launch.main("corebook")
        self.assertTrue(killed.is_set())
        self.assertEqual(calls, [1])

    def test_bad_params_then_discovery(self):
        bridge = launch.Bridge("corebook")
        replies = []
        bridge.send = replies.append
        bridge.accept(dict(method="tools/call", id=1, params=None))
        bridge.accept(dict(method="tools/list", id=2))
        bridge.queue.put(None)
        with patch.object(launch, "server", return_value=contextlib.nullcontext((Mock(), None))), \
                patch.object(launch, "exchange", return_value={"id": 2, "result": {"tools": []}}):
            bridge.run()
        self.assertEqual(replies[0]["error"]["code"], -32602)
        self.assertEqual(replies[1]["id"], 2)

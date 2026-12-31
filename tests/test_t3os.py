"""Contract checks for the optional T3OS integration. No screen required."""

import copy
import importlib.util
import unittest
from pathlib import Path
from types import SimpleNamespace

PATH = Path(__file__).resolve().parents[1] / "t3os/desktop.py"
spec = importlib.util.spec_from_file_location("adapter", PATH)
adapter = importlib.util.module_from_spec(spec)
spec.loader.exec_module(adapter)


class Desktop(unittest.TestCase):
    def route(self, name, **args):
        return adapter.translate(name, dict(host="studio", **args), ["studio"])["arguments"]

    def test_mouse_translation(self):
        self.assertEqual(
            self.route("drag", x1=10, y1=20, x2=30, y2=40),
            {"host": "studio", "from": {"x": 10, "y": 20}, "to": {"x": 30, "y": 40}},
        )
        self.assertEqual(self.route("scroll", x=5, y=4), {"x": 5, "y": 4, "dy": 3, "host": "studio"})
        self.assertEqual(self.route("scroll", direction="up", amount=4, x=5, y=4)["dy"], -4)
        self.assertEqual(self.route("click", x=1, y=2, count=2, button="right")["count"], 2)

    def test_key_translation(self):
        self.assertEqual(self.route("key", keys="cmd+l"), {"combo": "cmd+l", "host": "studio"})
        self.assertEqual(self.route("type_text", text="a\r\nb")["text"], "a\nb")
        with self.assertRaises(ValueError):
            self.route("key", keys="cmd+l Return")

    def test_no_fallback(self):
        for name in ("windows", "launch", "open_url"):
            with self.assertRaises(ValueError):
                self.route(name)
        for target in ("", None, "wrong"):
            with self.assertRaises(ValueError):
                adapter.translate("click", {"host": target}, ["studio"])
        with self.assertRaises(ValueError):
            self.route("scroll", direction="right", amount=1, x=0, y=0)

    def test_opt_in_preserves_schemas(self):
        tools = {
            k: (
                None,
                {
                    "name": k,
                    "description": "doc",
                    "inputSchema": {"type": "object", "properties": {}, "required": []},
                },
            )
            for k in ["launch", *sorted(adapter.SHARED)]
        }
        original = copy.deepcopy(tools)
        docs = adapter.catalog(SimpleNamespace(TOOLS=tools), ["studio"])
        self.assertEqual(tools, original)
        for doc in docs:
            schema = doc["inputSchema"]
            self.assertIn("host", schema["required"])
            if doc["name"] in adapter.SHARED:
                self.assertEqual(schema["properties"]["host"]["enum"], ["linux", "studio"])
            else:
                self.assertEqual(schema["properties"]["host"]["enum"], ["linux"])


class Protocol(unittest.TestCase):
    def run_call(self, arguments, hosts=(), name="screen_info", executable="/nonexistent"):
        import json
        import threading
        from unittest.mock import patch

        done = threading.Event()
        replies = []

        def send(reply):
            replies.append(reply)
            done.set()

        def lines():
            yield json.dumps(
                {
                    "jsonrpc": "2.0",
                    "id": 123,
                    "method": "tools/call",
                    "params": {"name": name, "arguments": arguments},
                }
            )
            self.assertTrue(done.wait(4))

        native = SimpleNamespace(
            session={"key": ""},
            send=send,
            content=lambda text: [{"type": "text", "text": text}],
            TOOLS={
                n: (
                    lambda: "Linux only",
                    {
                        "name": n,
                        "description": "test",
                        "inputSchema": {"type": "object", "properties": {}, "required": []},
                    },
                )
                for n in ["screen_info", "wait", "screenshot"]
            },
        )
        with patch.object(adapter.sys, "stdin", lines()):
            adapter.serve(native, list(hosts), executable)
        self.assertEqual(len(replies), 1)
        return replies[0]["result"]

    def test_native_null_and_mac_isolation(self):
        self.assertEqual(self.run_call(None)["content"][0]["text"], "Linux only")
        self.assertTrue(self.run_call([])["isError"])
        self.assertTrue(self.run_call({"host": "studio"})["isError"])
        self.assertTrue(self.run_call({}, ["studio"])["isError"])
        self.assertTrue(self.run_call({"host": "studio"}, ["studio"])["isError"])
        self.assertEqual(self.run_call({"host": "studio"}, ["studio"], "wait")["content"][0]["text"], "ok")

    def test_mac_process_errors_are_bounded(self):
        import tempfile

        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / "client"
            exe.write_text("#!/bin/sh\necho broken\n")
            exe.chmod(0o700)
            self.assertTrue(self.run_call({"host": "studio"}, ["studio"], executable=str(exe))["isError"])
            exe.write_text('#!/bin/sh\necho \'{"content":[{"type":"text","text":"Mac only"}]}\'\n')
            self.assertEqual(
                self.run_call({"host": "studio"}, ["studio"], executable=str(exe))["content"][0]["text"],
                "Mac only",
            )

    def test_cancel_before_start(self):
        job = adapter.Request()
        job.cancel()
        with self.assertRaisesRegex(RuntimeError, "Cancelled"):
            job.remote("/nonexistent", {"name": "click", "arguments": {"host": "studio"}})

    def test_ocr_coordinates_and_duplicates(self):
        data = "5\t1\t1\t1\t1\t1\t10\t10\t30\t20\t99\tHello\n5\t1\t1\t1\t1\t2\t45\t10\t40\t20\t80\tMac"
        rows = adapter.visual.lines(data)
        self.assertEqual(rows, [{"x": 47, "y": 20, "confidence": 0.8, "text": "Hello Mac"}])
        with self.assertRaises(ValueError):
            adapter.visual.checked_hit(rows + rows, None, None)

    def test_null_optional_and_forbidden_fields(self):
        self.assertEqual(
            self.run_call({"region": None}, name="screenshot")["content"][0]["text"], "Linux only"
        )
        self.assertTrue(self.run_call({"host": None})["isError"])
        self.assertTrue(self.run_call({"host": None}, ["studio"])["isError"])

    def test_protocol_null_params(self):
        import json
        from unittest.mock import patch

        replies = []
        desktop = SimpleNamespace(TOOLS={}, send=replies.append)
        stream = [
            json.dumps({"method": method, "params": value, "id": i})
            for i, (method, value) in enumerate([("tools/list", None), ("ping", None), ("tools/list", [])])
        ]
        with patch.object(adapter.sys, "stdin", stream):
            adapter.serve(desktop, [], "/nonexistent")
        self.assertTrue(replies[0]["result"]["tools"])
        self.assertEqual(replies[1]["result"], {})
        self.assertEqual(replies[2]["error"]["code"], -32602)

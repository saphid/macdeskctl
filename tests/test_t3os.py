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
            self.assertNotIn("host", schema["required"])
            if doc["name"] in adapter.SHARED:
                self.assertEqual(schema["properties"]["host"]["enum"], ["studio"])
            else:
                self.assertNotIn("host", schema["properties"])

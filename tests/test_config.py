import json
import os
from pathlib import Path
import runpy
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
CLIENTS = [ROOT / "bookscreen/bookscreen", ROOT / "peephole/launch.py"]


class Configuration(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        for context in (patch.dict(os.environ, HOME=tmp.name),
                        patch.object(sys, "path", [str(ROOT / "peephole"), *sys.path])):
            context.start()
            self.addCleanup(context.stop)
        self.config = Path(tmp.name) / ".config/bookscreen/items.json"
        self.config.parent.mkdir(parents=True)
        self.ids = {name: letter * 26 for name, letter in
                    zip(("forgebook", "corebook", "relaybook"), "abc")}

    def test_valid_ids(self):
        self.config.write_text(json.dumps(self.ids))
        for client in CLIENTS:
            self.assertEqual(runpy.run_path(str(client))["configured_items"](), self.ids)

    def test_missing_or_invalid_config(self):
        for fixture in (None, {}, {**self.ids, "corebook": "invalid"},
                        {**self.ids, "other": "d" * 26}):
            if fixture is not None:
                self.config.write_text(json.dumps(fixture))
            for client in CLIENTS:
                with self.assertRaises(ValueError):
                    runpy.run_path(str(client))["configured_items"]()

    def test_migrate_once(self):
        from book_config import migrate
        old = Path.home() / ".local/share/peephole/launch.py"
        old.parent.mkdir(parents=True)
        old.write_text(f"ITEMS = {self.ids!r}\nraise AssertionError()")
        self.assertEqual(migrate(), self.ids)
        self.assertEqual(self.config.stat().st_mode & 0o777, 0o600)
        old.write_text("ITEMS = {}")
        self.assertEqual(migrate(), self.ids)

    def test_conflicting_installations(self):
        from book_config import migrate
        for index, name in enumerate(("peephole/launch.py", "bookscreen/bookscreen")):
            old = Path.home() / ".local/share" / name
            old.parent.mkdir(parents=True)
            old.write_text("ITEMS = " + repr(dict(self.ids, corebook="de"[index]*26)))
        with self.assertRaises(ValueError):
            migrate()
        self.assertFalse(self.config.exists())

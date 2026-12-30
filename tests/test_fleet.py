from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "peephole"))
import doctor
import fleet


class Fleet(unittest.TestCase):
    def test_misrouted_disabled_and_wrong_home(self):
        records = {}
        for host in fleet.BOOKS:
            home = "/Users/" + host
            records[host] = dict(home=home, servers={
                "peephole_" + target: dict(enabled=True, command=home+"/.local/bin/peephole-book",
                                           args=[target]) for target in fleet.BOOKS})
        self.assertEqual(fleet.compare(records), [])
        records["corebook"]["servers"]["peephole_forgebook"]["args"] = ["corebook"]
        records["relaybook"]["servers"]["peephole_corebook"]["command"] = "/wrong"
        records["forgebook"]["servers"]["peephole_relaybook"]["enabled"] = False
        self.assertCountEqual(fleet.compare(records), [
            "corebook/peephole_forgebook: check args",
            "relaybook/peephole_corebook: check command",
            "forgebook/peephole_relaybook: check enabled"])

    def test_skill_drift_and_routing_upgrade(self):
        with tempfile.TemporaryDirectory() as tmp:
            note = Path(tmp) / "facts"
            note.write_text("Other rules\n")
            rule = "- **Mac desktop control** example\n"
            fleet.install_route(note, rule)
            fleet.install_route(note, rule)
            self.assertEqual(note.read_text(), "Other rules\n\n" + rule)
            self.assertTrue(doctor.routing_ok(note, rule.strip()))
            paths = {"skill": note}
            before = doctor.hashes(paths)
            note.write_text("stale")
            self.assertFalse(doctor.routing_ok(note, rule.strip()))
            self.assertEqual(doctor.drift(before, doctor.hashes(paths)), ["skill"])

    def test_cache_recipe_and_artifacts(self):
        import hashlib
        import os
        import subprocess
        script = Path(__file__).resolve().parents[1]/"peephole/build-source"
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fixture = root/"recipe"
            # Stop at a cache miss, before any compiler download.
            fixture.write_text(script.read_text().split("mkdir src")[0]+"exit 77\n")
            def run():
                return subprocess.run(["bash", str(fixture)], env=dict(os.environ, HOME=tmp),
                                      input=b"source", capture_output=True).returncode
            digest = lambda b: hashlib.sha256(b).hexdigest()
            key = digest((digest(fixture.read_bytes())+"\n"+digest(b"source")+"  source.tar\n").encode())
            cache = root/"Library/Caches/bookscreen"/key
            cache.mkdir(parents=True)
            artifacts = ("arm64", "x86_64", "discovery-arm64", "discovery-x86_64")
            for arch in artifacts:
                (cache/arch).write_bytes(b"ok")
                (cache/arch).chmod(0o700)
            (cache/"SHA256SUMS").write_text("".join(digest(b"ok")+"  "+a+"\n" for a in artifacts))
            self.assertEqual(run(), 0)
            (cache/"arm64").write_bytes(b"bad")
            self.assertEqual(run(), 77)
            (cache/"arm64").write_bytes(b"ok")
            (cache/"discovery-arm64").write_bytes(b"bad")
            self.assertEqual(run(), 77)
            (cache/"discovery-arm64").write_bytes(b"ok")
            fixture.write_text(fixture.read_text()+"# recipe change\n")
            self.assertEqual(run(), 77)

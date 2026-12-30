import contextlib
from pathlib import Path
import subprocess
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "peephole"))
import launch


class Tunnel(unittest.TestCase):
    def setUp(self):
        self.now = 0
        self.sleeps = []
        self.ready = float("inf")
        self.tunnel = Mock()
        self.tunnel.poll.return_value = None
        self.check = Mock()
        self.login = Mock(side_effect=AssertionError("unexpected login"))
        sock = Mock()
        sock.getsockname.return_value = ("fake", 1234)
        patches = patch.dict(vars(launch),
            LOCAL="here", read_login=self.login,
            child=Mock(return_value=contextlib.nullcontext(self.tunnel)),
            socket=SimpleNamespace(socket=lambda: contextlib.nullcontext(sock)),
            sp=SimpleNamespace(run=self.check, DEVNULL=subprocess.DEVNULL),
            os=SimpleNamespace(path=SimpleNamespace(exists=lambda path: self.now >= self.ready)),
            time=SimpleNamespace(monotonic=lambda: self.now, sleep=self.sleep))
        patches.start()
        self.addCleanup(patches.stop)

    def sleep(self, seconds):
        self.assertGreater(seconds, 0)
        self.sleeps.append(seconds)
        self.assertLess(len(self.sleeps), 200)
        self.now += seconds

    def test_verified_readiness(self):
        for delay in (0, .005, .410, 2, 9.521, 9.6):
            with self.subTest(delay=delay):
                self.now = 0
                self.sleeps.clear()
                self.check.reset_mock()
                self.ready = delay
                with launch.route("there") as pair:
                    self.assertEqual(pair, (1234, self.tunnel))
                    self.check.assert_called_once()
                    args, kwargs = self.check.call_args
                    self.assertEqual(args[0][-3:], ["-O", "check", "there"])
                    self.assertEqual(kwargs, dict(check=True, timeout=3, stderr=subprocess.DEVNULL))
                    self.assertLessEqual(self.now - delay, .011 if delay < .5 else .081)

    def assert_rejected(self, error):
        with self.assertRaises(error), launch.server("there"):
            self.fail("unexpected session")
        self.login.assert_not_called()

    def test_missing_socket(self):
        self.assert_rejected(TimeoutError)
        self.assertAlmostEqual(self.now, 9.6)
        self.check.assert_not_called()

    def test_exit_with_socket(self):
        self.ready = 0
        self.tunnel.poll.return_value = 1
        self.assert_rejected(RuntimeError)
        self.check.assert_not_called()
        self.assertFalse(self.sleeps)

    def test_failed_verification(self):
        self.ready = 0
        self.check.side_effect = subprocess.CalledProcessError(1, "check")
        self.assert_rejected(subprocess.CalledProcessError)
        self.check.assert_called_once()

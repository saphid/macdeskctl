"""Exercise the real reader and worker with a synthetic SSH master and MCP child."""
import contextlib
import json
from pathlib import Path
import sys
import threading
import time
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "peephole"))
import launch


def sample(mode, delay=.410):
    polling, closed, done = threading.Event(), threading.Event(), threading.Event()
    replies, sent, stamps = [], [], []
    login = Mock(return_value=("dummy", "fixture"))
    sock = Mock()
    sock.getsockname.return_value = ("fake", 1234)

    def exists(path):
        if not polling.is_set():
            stamps.append(time.monotonic())
            polling.set()
            return False
        return time.monotonic() - stamps[0] >= delay

    @contextlib.contextmanager
    def child(args, **kwargs):
        if "-M" in args:
            try:
                yield Mock(poll=lambda: None)
            finally:
                closed.set()
        else:
            proc = Mock()

            def write(line):
                message = json.loads(line)
                sent.append(message["method"])
                proc.stdout.readline.return_value = json.dumps(
                    dict(id=message["id"], result=dict(tools=[]))).encode() + b"\n"

            proc.stdin.write.side_effect = write
            yield proc

    def messages():
        yield b'{"method":"tools/call","id":1,"params":{"name":"screen_info"}}\n'
        assert polling.wait(2)
        stamps.append(time.monotonic())
        if mode == "cancel":
            yield b'{"method":"notifications/cancelled","params":{"requestId":1}}\n'
            yield b'{"method":"tools/list","id":2}\n'
            assert done.wait(3)

    def send(self, message):
        replies.append(message)
        stamps.append(time.monotonic())
        done.set()

    fake_os = Mock(wraps=launch.os)
    fake_os.path.exists.side_effect = exists
    with patch.object(launch, "LOCAL", "forgebook"), patch.object(launch, "child", child), \
            patch.object(launch.socket, "socket", return_value=contextlib.nullcontext(sock)), \
            patch.object(launch, "os", fake_os), \
            patch.object(launch.sp, "run") as check, patch.object(launch, "read_login", login), \
            patch.object(launch.Bridge, "send", send), patch.object(sys, "stdin", SimpleNamespace(buffer=messages())):
        launch.main("corebook")
    if mode == "eof":
        stamps.append(time.monotonic())
    assert closed.is_set()
    assert sent == (["tools/list"] if mode == "cancel" else [])
    assert replies == ([dict(id=2, result=dict(tools=[]))] if mode == "cancel" else [])
    return (stamps[2] - stamps[1]) * 1000, check.call_count, login.call_count


class SetupCancel(unittest.TestCase):
    def test_interrupt_wait(self):
        for mode in ("cancel", "eof"):
            with self.subTest(mode=mode):
                _, checks, logins = sample(mode)
                self.assertEqual((checks, logins), (0, 0))

    def test_cancel_during_verification_skips_login(self):
        cancelled = threading.Event()
        fake_os = Mock(wraps=launch.os)
        fake_os.path.exists.return_value = True
        with patch.object(launch, "LOCAL", "forgebook"), \
                patch.object(launch, "child", return_value=contextlib.nullcontext(Mock(poll=lambda: None))), \
                patch.object(launch.socket, "socket") as socket, \
                patch.object(launch, "os", fake_os), \
                patch.object(launch.sp, "run", side_effect=lambda *a, **kw: cancelled.set()) as check, \
                patch.object(launch, "read_login") as login:
            socket.return_value.__enter__.return_value.getsockname.return_value = ("fake", 1234)
            with self.assertRaises(RuntimeError), launch.server("corebook", cancelled):
                self.fail("unexpected session")
            check.assert_called_once()
            login.assert_not_called()

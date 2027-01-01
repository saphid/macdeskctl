import contextlib
import io
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "peephole"))
import launch


def child(data):
    return Mock(stdin=io.BytesIO(), stdout=io.BytesIO(data)), None


CALL = {"id": 1, "method": "tools/call"}
FRAME = '{"jsonrpc":"2.0", "id":1, "result":{"text":"☀\\n"}}\n'.encode()


class Relay(unittest.TestCase):
    def test_only_matching_result_keeps_wire_format(self):
        notice = b'{"method": "progress"}\n'
        stale = b'{"id":"1", "result":{}}\n'
        bridge = launch.Bridge("corebook")
        bridge.pair = child(notice + stale + FRAME)
        bridge.connected = True
        output = io.TextIOWrapper(io.BytesIO(), encoding="utf-8")
        with contextlib.redirect_stdout(output):
            bridge.process(launch.Request(CALL))
            bridge.accept({"method": "ping", "id": 2})
        self.assertEqual(output.buffer.getvalue(),
                         b'{"method":"progress"}\n{"id":"1","result":{}}\n' + FRAME +
                         b'{"jsonrpc":"2.0","id":2,"result":{}}\n')

    def test_invalid_frames_reset_and_cannot_leak_into_retry(self):
        for bad in (FRAME[:-1], FRAME[:20], b'[]\n', b'{bad}\n', b'{}{}\n',
                    b'{"id":true}\n', b'{"id":1.0}\n', b'{"id":2,"id":1}\n',
                    b'{"id":1,"result":{"n":NaN}}\n', b'{"id":1,\r"result":{}}\n',
                    b'{"id":1,"result":"\xff"}\n'):
            with self.subTest(bad=bad):
                bridge = launch.Bridge("corebook")
                bridge.pair = child(bad)
                bridge.connected = True
                replies = []
                bridge.send = replies.append
                bridge.accept(CALL)
                bridge.accept(dict(CALL, id="next"))
                bridge.queue.put(None)
                fresh = FRAME.replace(b':1', b':"next"')
                with patch.object(launch, "server", return_value=contextlib.nullcontext(child(fresh))):
                    bridge.run()
                self.assertTrue(replies[0]["result"]["isError"])
                self.assertEqual(replies[0]["id"], 1)
                self.assertEqual(replies[1:], [fresh])

    def test_cancelled_complete_response_does_not_escape_or_affect_another_client(self):
        one, two = launch.Bridge("corebook"), launch.Bridge("relaybook")
        for bridge in (one, two):
            bridge.pair = child(FRAME)
            bridge.connected = True
            bridge.send = Mock()
            bridge.accept(CALL)
        def finish():
            one.accept({"method": "notifications/cancelled", "params": {"requestId": 1}})
            return FRAME
        one.pair[0].stdout = Mock()
        one.pair[0].stdout.readline.side_effect = finish
        one.process(one.queue.get())
        two.process(two.queue.get())
        one.pair[0].kill.assert_called_once()
        one.send.assert_not_called()
        two.send.assert_called_once_with(FRAME)

    def test_errors_replay_and_list_still_use_objects(self):
        error = b'{"jsonrpc":"2.0","id":1,"error":{"code":-1,"message":"failed"}}\n'
        self.assertEqual(launch.exchange(child(error), CALL, self.fail), json.loads(error))
        with self.assertRaises(RuntimeError):
            launch.exchange(child(error), {"method": "initialize", "id": 1}, self.fail, replay=True)
        bridge = launch.Bridge("relaybook")
        bridge.pair = child(b'{"id":0,"result":{"tools":[{"description":"test"}]}}\n')
        bridge.send = Mock()
        bridge.process(launch.Request({"id": 0, "method": "tools/list"}))
        self.assertEqual(bridge.send.call_args.args[0]["result"]["tools"][0]["description"],
                         "relaybook shared desktop. test")

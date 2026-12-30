"""Run Peephole on the calling Mac. Only open the credential and tunnel on tools/call."""
import contextlib
import keychain
import json
import os
from pathlib import Path
import queue
import threading
import signal
import socket
import subprocess as sp
import sys
import tempfile
import time

# The installer places the shared module beside the executable.
if not Path(__file__).resolve().with_name("book_config.py").exists():
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from book_config import BOOKS, ConfigError, configured_items


LOCAL = sp.check_output(["/bin/hostname", "-s"], text=True).strip()
HOME = Path.home()
BIN = HOME / ".local/share/peephole/peephole"
SSH = ["/usr/bin/ssh", "-nT", "-oBatchMode=yes", "-oStrictHostKeyChecking=yes",
       "-oConnectTimeout=8", "-oExitOnForwardFailure=yes", "-oControlPersist=no"]


@contextlib.contextmanager
def child(*args, **kwargs):
    proc = sp.Popen(*args, **kwargs)
    try:
        yield proc
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except sp.TimeoutExpired:
            proc.kill()
            proc.wait()


@contextlib.contextmanager
def route(target):
    if target == LOCAL:
        yield 5900, None
        return
    with tempfile.TemporaryDirectory(dir="/tmp") as directory:
        control = directory + "/ssh"
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        forward = f"127.0.0.1:{port}:127.0.0.1:5900"
        with child(SSH + ["-M", "-N", "-S", control, "-L", forward, target]) as tunnel:
            for _ in range(120):
                if tunnel.poll() is not None:
                    raise RuntimeError("SSH forwarding failed")
                if os.path.exists(control):
                    sp.run(SSH + ["-S", control, "-O", "check", target],
                           check=True, timeout=3, stderr=sp.DEVNULL)
                    break
                time.sleep(.08)
            else:
                raise TimeoutError("SSH tunnel not ready")
            yield port, tunnel


def read_login(target):
    item = configured_items()[target]
    local = LOCAL in ("corebook", "relaybook")
    seed = os.getenv("PEEPHOLE_SEED") == "1"
    if local and (seed or os.getenv("PEEPHOLE_LOCAL_ONLY") == "1"):
        cached = keychain.read(item)
        if cached:
            return cached
        if not seed:
            raise RuntimeError("Local Keychain login unavailable")
    agent = [HOME / ".local/bin/op-agent"]
    if LOCAL == "forgebook" and "SSH_CONNECTION" in os.environ:
        agent = SSH + ["lxso1", "/usr/local/bin/op-agent"]
    result = sp.run([*agent, "item", "get", item, "--vault", "Agents",
                     "--format", "json"], capture_output=True, timeout=20)
    # A refused vault operation must never trigger a cached login.
    if local and not seed and result.returncode == 255 and any(
        reason in result.stderr for reason in
        (b"Connection timed out", b"Operation timed out", b"No route to host",
         b"Network is unreachable", b"Connection refused", b"Could not resolve hostname")
    ):
        cached = keychain.read(item)
        if cached:
            print("lxso1 unreachable, using cached Screen Sharing login", file=sys.stderr)
            return cached
    result.check_returncode()
    raw = result.stdout
    fields = {f["id"]: f.get("value") for f in json.loads(raw)["fields"]}
    login = [fields.get(k) for k in ("username", "password")]
    if not all(isinstance(v, str) and v for v in login):
        raise ValueError("Missing 1Password login fields")
    if local and seed:
        keychain.save(item, login)
    return login


@contextlib.contextmanager
def server(target=None):
    with contextlib.ExitStack() as stack:
        port, tunnel = stack.enter_context(route(target)) if target else (1, None)
        args = [BIN, "--host", "127.0.0.1", "--port", str(port)]
        env = {}
        fds = ()
        if target:
            user, password = (v.encode() for v in read_login(target))
            for value in (user, password):
                if not 0 < len(value) < 64 or any(b in value for b in (0, 10, 13)):
                    raise ValueError("Invalid Apple login field")
            env["PEEPHOLE_USER"] = user.decode()
            r, w = os.pipe()
            with os.fdopen(w, "wb") as stream:
                stream.write(password)
            fds = (r,)
            args += ["--password-file", f"/dev/fd/{r}"]
        try:
            proc = stack.enter_context(child(args, env=env, stdin=sp.PIPE, stdout=sp.PIPE,
                                              pass_fds=fds))
        finally:
            for fd in fds:
                os.close(fd)
        yield proc, tunnel


def unique_fields(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError("Duplicate Peephole response field")
    return fields


def invalid_number(value):
    raise ValueError("Invalid Peephole response number")


def exchange(pair, request, send, replay=False, deadline=None):
    proc, tunnel = pair
    if tunnel and tunnel.poll() is not None:
        raise RuntimeError("SSH connection closed")
    remaining = 10 if deadline is None else deadline - time.monotonic()
    if remaining <= 0:
        raise TimeoutError()
    timer = threading.Timer(remaining, proc.kill)
    timer.start()
    try:
        proc.stdin.write(json.dumps(request).encode() + b"\n")
        proc.stdin.flush()
        if "id" in request:
            while True:
                line = proc.stdout.readline()
                if not line:
                    raise RuntimeError("Peephole exited")
                if not line.endswith(b"\n") or line.find(b"\r", 0, len(line) - 2) >= 0:
                    raise ValueError("Invalid Peephole frame")
                response = json.loads(line.decode("utf-8"), object_pairs_hook=unique_fields,
                                      parse_constant=invalid_number)
                if not isinstance(response, dict):
                    raise ValueError("Expected a Peephole object")
                reply_id = response.get("id")
                if reply_id is not None and type(reply_id) not in (int, str):
                    raise ValueError("Invalid Peephole response ID")
                if reply_id == request["id"]:
                    if replay and "error" in response:
                        raise RuntimeError("Initialization failed")
                    # Only this unmodified result can reuse its complete wire frame.
                    if (not replay and request.get("method") == "tools/call"
                            and response.get("jsonrpc") == "2.0" and "error" not in response
                            and isinstance(response.get("result"), dict)):
                        return line
                    return response
                if not replay:
                    send(response)
    finally:
        timer.cancel()
        timer.join()


def error_response(request, target, error):
    if isinstance(error, ConfigError):
        message = str(error)
    elif isinstance(error, sp.CalledProcessError) and "item" in error.cmd:
        message = "1Password lookup failed. Check op-agent and the Agents vault."
    elif isinstance(error, sp.TimeoutExpired):
        message = "Connection or login timed out."
    else:
        message = "Check the SSH route, local configuration and Screen Sharing login."
    text = f"{target}: {message} Inspect a fresh screenshot before retrying input."
    return {"jsonrpc": "2.0", "id": request["id"], "result": {
        "isError": True, "content": [{"type": "text", "text": text}]}}


# A single writer preserves gesture order. The reader remains available for
# cancellation and ping even while the child is waiting for a frame.
class Request:
    def __init__(self, message):
        self.message = message
        self.cancelled = False
        self.proc = None
        self.deadline = time.monotonic() + 100


class Bridge:
    def __init__(self, target):
        self.target = target
        self.pending = {}
        self.lock = threading.Lock()
        self.output = threading.Lock()
        self.queue = queue.Queue()
        self.handshake = []
        self.stack = contextlib.ExitStack()
        self.pair = None
        self.connected = False

    def send(self, message):
        with self.output:
            if isinstance(message, bytes):
                sys.stdout.buffer.write(message)
                sys.stdout.buffer.flush()
            else:
                print(json.dumps(message, separators=(",", ":")), flush=True)

    def accept(self, message):
        method = message.get("method")
        if "id" in message and type(message["id"]) not in (str, int):
            self.send({"jsonrpc": "2.0", "id": None,
                       "error": {"code": -32600, "message": "Invalid request ID"}})
            return
        if not isinstance(message.get("params", {}), dict):
            if "id" in message:
                self.send({"jsonrpc": "2.0", "id": message["id"],
                           "error": {"code": -32602, "message": "Expected object parameters"}})
            return
        if method == "tools/call" and "id" not in message:
            return
        if method == "ping" and "id" in message:
            self.send({"jsonrpc": "2.0", "id": message["id"], "result": {}})
            return
        if method == "notifications/cancelled":
            with self.lock:
                item = self.pending.get(message.get("params", {}).get("requestId"))
                if item and item.message["method"] != "initialize":
                    item.cancelled = True
                    # Killing this disposable child also stops in-progress input.
                    # Some bytes may already have reached the Mac. Never replay.
                    if item.proc is not None:
                        item.proc.kill()
            return
        item = Request(message)
        if "id" in message:
            with self.lock:
                if message["id"] in self.pending:
                    self.send({"jsonrpc": "2.0", "id": message["id"],
                               "error": {"code": -32600, "message": "Duplicate active ID"}})
                    return
                self.pending[message["id"]] = item
        self.queue.put(item)

    def reset(self):
        self.stack.close()
        self.pair = None
        self.connected = False

    def connect(self, live):
        self.reset()
        self.pair = self.stack.enter_context(server(self.target if live else None))
        self.connected = live
        for message in self.handshake:
            exchange(self.pair, message, self.send, replay=True)

    def process(self, item):
        request = item.message
        method = request.get("method")
        live = method == "tools/call"
        if self.pair is None or (live and not self.connected):
            self.connect(live)
        proc, tunnel = self.pair
        if tunnel and tunnel.poll() is not None:
            if live and request.get("params", {}).get("name") not in ("screenshot", "screen_info"):
                raise RuntimeError("Lost connection before input")
            self.connect(live)
            proc, _ = self.pair
        with self.lock:
            if item.cancelled:
                return
            if time.monotonic() >= item.deadline:
                raise TimeoutError()
            item.proc = proc
        try:
            response = exchange(self.pair, request, self.send, deadline=item.deadline)
        finally:
            with self.lock:
                item.proc = None
        if method in ("initialize", "notifications/initialized"):
            self.handshake.append(request)
        if response and not item.cancelled:
            if method == "tools/list":
                for tool in response.get("result", {}).get("tools", []):
                    tool["description"] = f'{self.target} shared desktop. ' + tool.get("description", "")
            self.send(response)

    def run(self):
        try:
            while (item := self.queue.get()) is not None:
                message = item.message
                try:
                    if not item.cancelled:
                        self.process(item)
                except (OSError, ValueError, RuntimeError, RecursionError, sp.SubprocessError, TypeError) as error:
                    self.reset()
                    if not item.cancelled and "id" in message:
                        if message.get("method") == "tools/call":
                            self.send(error_response(message, self.target, error))
                        else:
                            self.send({"jsonrpc": "2.0", "id": message["id"],
                                       "error": {"code": -32603, "message": "Peephole unavailable"}})
                finally:
                    with self.lock:
                        if "id" in message:
                            self.pending.pop(message["id"], None)
        finally:
            self.reset()


def main(target):
    if target not in BOOKS or LOCAL not in BOOKS:
        raise SystemExit("unknown Book")
    bridge = Bridge(target)
    thread = threading.Thread(target=bridge.run)
    thread.start()
    try:
        for line in sys.stdin.buffer:
            try:
                message = json.loads(line)
                if not isinstance(message, dict) or not isinstance(message.get("method"), str):
                    continue
                bridge.accept(message)
            except (ValueError, TypeError, AttributeError):
                bridge.send({"jsonrpc": "2.0", "id": None,
                             "error": {"code": -32700, "message": "Invalid MCP request"}})
    finally:
        # EOF is a disconnect, not permission to finish the input queue.
        with bridge.lock:
            for item in bridge.pending.values():
                item.cancelled = True
                if item.proc:
                    item.proc.kill()
        bridge.queue.put(None)
        thread.join()


if __name__ == "__main__":
    def stop(*_):
        raise SystemExit(0)
    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGHUP, stop)
    main(sys.argv[1])

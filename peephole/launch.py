"""Run Peephole on the calling Mac. Only open the credential and tunnel on tools/call."""
import contextlib
import io
import keychain
import json
import os
from pathlib import Path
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


def exchange(pair, line, emit=True):
    proc, tunnel = pair
    if tunnel and tunnel.poll() is not None:
        raise RuntimeError("SSH connection closed")
    request = json.loads(line)
    proc.stdin.write(line)
    proc.stdin.flush()
    if "id" in request and "method" in request:
        while True:
            response = proc.stdout.readline()
            if not response:
                raise RuntimeError("Peephole exited")
            if emit:
                sys.stdout.buffer.write(response)
                sys.stdout.buffer.flush()
            if json.loads(response).get("id") == request["id"]:
                return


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


def resume(fd, pid, count):
    # Drain before waiting. A failed writer must never leave a truncated action.
    with os.fdopen(fd, "rb") as pipe:
        pending = io.BytesIO(pipe.read())
    if os.waitpid(pid, 0)[1]:
        raise RuntimeError("Incomplete discovery handoff")
    handshake = [pending.readline() for _ in range(count)]

    def lines():
        for line in pending:
            if not line.endswith(b"\n"):
                line += sys.stdin.buffer.readline()
            yield line
        yield from sys.stdin.buffer

    return handshake, lines()


def main(target, handoff=None):
    if target not in BOOKS or LOCAL not in BOOKS:
        raise SystemExit("unknown Book")
    with contextlib.ExitStack() as stack:
        handshake, lines = handoff or ([], sys.stdin.buffer)
        unopened = object()
        pair = unopened
        connected = False
        for line in lines:
            request = json.loads(line)
            method = request.get("method")
            if method != "tools/call":
                if pair is unopened:
                    pair = stack.enter_context(server())
                    for message in handshake:
                        exchange(pair, message, emit=False)
                if method in ("initialize", "notifications/initialized"):
                    handshake.append(line)
                exchange(pair, line)
                continue
            try:
                if not connected:
                    stack.close()
                    pair = stack.enter_context(server(target))
                    for message in handshake:
                        exchange(pair, message, emit=False)
                    connected = True
                exchange(pair, line)
            except (OSError, ValueError, RuntimeError, sp.SubprocessError, TypeError) as error:
                # Restore discovery, but never resend an action whose outcome is unknown.
                stack.close()
                connected = False
                if "id" in request:
                    print(json.dumps(error_response(request, target, error)), flush=True)
                pair = stack.enter_context(server())
                for message in handshake:
                    exchange(pair, message, emit=False)


if __name__ == "__main__":
    def stop(*_):
        raise SystemExit(0)
    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGHUP, stop)
    handoff = resume(*map(int, sys.argv[2:])) if len(sys.argv) == 5 else None
    main(sys.argv[1], handoff)

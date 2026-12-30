#!/usr/bin/env python3
"""Opt-in Bookscreen adapter for T3OS desktop_mcp.py. No changes to the system copy."""

import argparse
import copy
import importlib.util
import json
import os
import subprocess
import sys
import threading
from pathlib import Path

DESKTOP = Path("/usr/local/lib/t3os/desktop_mcp.py")
SHARED = {
    "screen_info",
    "screenshot",
    "click",
    "move",
    "drag",
    "type_text",
    "key",
    "scroll",
    "wait",
}
GUIDE = """
Omit host for this thread's Linux desktop. For a shared Mac, pass its exact profile as host
on EVERY observation and action. Take a screenshot, confirm screen_info and warn before
input. A Mac is never a private Linux display. Use the latest full screenshot coordinates.
Check the effect of input before continuing. Never retry an uncertain action blindly.
Use Bookscreen directly for Mac OCR and crops. No remote launch, open_url or windows."""


def catalog(desktop, hosts):
    tools = []
    for name, (_, original) in desktop.TOOLS.items():
        schema = copy.deepcopy(original)
        if name in SHARED:
            schema["inputSchema"]["properties"]["host"] = {
                "type": "string",
                "enum": hosts,
                "description": "Shared Mac profile. Omit for the Linux desktop.",
            }
            note = {
                "screen_info": "For a Mac returns desktop name and dimensions, no DISPLAY.",
                "screenshot": "Mac screenshots have their own scale and no T3OS bar.",
                "key": "On Mac use one chord, e.g. cmd+l or Return.",
                "scroll": "Mac supports up and down only.",
                "wait": "For either desktop, pause the caller for at most 30 seconds.",
            }.get(name, "On Mac this controls a shared desktop.")
            schema["description"] += "\n" + note
        else:
            schema["description"] += "\nLinux only. Never use to act on a Mac."
        tools.append(schema)
    return tools


def translate(name, args, hosts):
    """Convert one T3OS gesture, without switching targets or running shell input."""
    a = dict(args)
    host = a.pop("host")
    if host not in hosts:
        raise ValueError("Unknown Mac profile. No action sent.")
    if name not in SHARED:
        raise ValueError(f"{name} requires a local Linux desktop. No action sent.")
    if name == "drag":
        a = {"from": {"x": a["x1"], "y": a["y1"]}, "to": {"x": a["x2"], "y": a["y2"]}}
    elif name == "key":
        keys = a["keys"].strip()
        if not keys or len(keys.split()) != 1:
            raise ValueError("Use one Mac chord at a time.")
        a = {"combo": keys}
    elif name == "scroll":
        direction, steps = a.pop("direction", "down"), a.pop("amount", 3)
        if direction not in ("up", "down") or type(steps) is not int or not 1 <= steps <= 100:
            raise ValueError("Use up or down with 1–100 steps on Mac.")
        a["dy"] = steps if direction == "down" else -steps
    elif name == "type_text":
        a["text"] = a["text"].replace("\r\n", "\n")
    return {"name": name, "arguments": dict(a, host=host)}


def serve(desktop, hosts, executable):
    # Keep T3OS ownership, thread metadata and local call handling unchanged.
    # Delegate Mac requests to the real Bookscreen stdio transport, including cancellation.
    backend = None
    pending = set()
    local_input = threading.Lock()

    def local_call(rid, params):
        # The T3OS mouse and keyboard have separate locks. A click can otherwise
        # move focus halfway through type_text even though both calls return ok.
        if params.get("name") not in {
            "click",
            "move",
            "drag",
            "key",
            "type_text",
            "scroll",
            "launch",
            "open_url",
        }:
            desktop.call(rid, params)
        elif not local_input.acquire(blocking=False):
            failure(rid, "Linux desktop is busy. Check focus before sending more input.")
        else:
            try:
                desktop.call(rid, params)
            finally:
                local_input.release()

    lock = threading.Lock()

    def failure(rid, message):
        desktop.send(
            {
                "jsonrpc": "2.0",
                "id": rid,
                "result": {
                    "isError": True,
                    "content": [{"type": "text", "text": message}],
                },
            }
        )

    def relay(child):
        try:
            for line in child.stdout:
                response = json.loads(line)
                rid = response.get("id")
                with lock:
                    if rid not in pending:
                        continue
                    pending.remove(rid)
                desktop.send(response)
        finally:
            with lock:
                lost = list(pending)
                pending.clear()
            for rid in lost:
                failure(rid, "Bookscreen stopped. Check the Mac before retrying.")

    def write(msg):
        print(json.dumps(msg), file=backend.stdin, flush=True)

    try:
        for line in sys.stdin:
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            if not isinstance(msg, dict):
                continue
            method, rid = msg.get("method"), msg.get("id")
            if rid is not None and type(rid) not in (int, str):
                continue
            params = msg.get("params") or {}
            if not isinstance(params, dict):
                if rid is not None:
                    failure(rid, "Expected an object for params")
                continue
            if method == "notifications/cancelled" and backend:
                with lock:
                    target = params.get("requestId")
                    cancelled = type(target) in (int, str) and target in pending
                    if cancelled:
                        pending.remove(target)
                if cancelled and backend.poll() is None:
                    try:
                        write(msg)
                    except BrokenPipeError:
                        pass
                continue
            if rid is None or not method:
                continue
            if method == "initialize":
                info = (
                    desktop.SHARED.format(d=desktop.SHARED_DISPLAY)
                    if desktop.SHARED_DISPLAY
                    else desktop.SCREENS
                )
                result = {
                    "protocolVersion": params.get("protocolVersion", "2025-06-18"),
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "desktop", "version": "1"},
                    "instructions": info + GUIDE + "\nMac profiles: " + ", ".join(hosts),
                }
            elif method == "tools/list":
                result = {"tools": catalog(desktop, hosts)}
            elif method == "ping":
                result = {}
            elif method == "tools/call":
                args = params.get("arguments", {})
                if not isinstance(args, dict):
                    failure(rid, "Expected an arguments object.")
                    continue
                if "host" not in args:
                    threading.Thread(target=local_call, args=(rid, params), daemon=True).start()
                    continue
                try:
                    name = params["name"]
                    remote = translate(name, args, hosts)
                    if name == "wait":
                        # Only pause the caller. T3OS wait() never allocates a display.
                        threading.Thread(
                            target=desktop.call,
                            args=(rid, {"name": "wait", "arguments": {"seconds": args.get("seconds", 1)}}),
                            daemon=True,
                        ).start()
                        continue
                    if backend is not None and backend.poll() is not None:
                        raise RuntimeError("Bookscreen stopped. Restart the adapter.")
                    if backend is None:
                        backend = subprocess.Popen(
                            [executable, "mcp"],
                            stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE,
                            text=True,
                        )
                        write(
                            {
                                "jsonrpc": "2.0",
                                "id": 0,
                                "method": "initialize",
                                "params": {
                                    "protocolVersion": "2025-06-18",
                                    "capabilities": {},
                                    "clientInfo": {"name": "desktop", "version": "1"},
                                },
                            }
                        )
                        if "result" not in json.loads(backend.stdout.readline()):
                            raise RuntimeError("Bookscreen initialization failed")
                        write({"jsonrpc": "2.0", "method": "notifications/initialized"})
                        threading.Thread(target=relay, args=(backend,), daemon=True).start()
                    with lock:
                        if backend.poll() is not None:
                            raise RuntimeError("Bookscreen stopped. Restart the adapter.")
                        pending.add(rid)
                    write({"jsonrpc": "2.0", "id": rid, "method": method, "params": remote})
                except (
                    KeyError,
                    TypeError,
                    AttributeError,
                    ValueError,
                    RuntimeError,
                    OSError,
                ) as exc:
                    with lock:
                        pending.discard(rid)
                    failure(rid, str(exc))
                continue
            else:
                desktop.send(
                    {
                        "jsonrpc": "2.0",
                        "id": rid,
                        "error": {"code": -32601, "message": "Unknown method"},
                    }
                )
                continue
            desktop.send({"jsonrpc": "2.0", "id": rid, "result": result})
    finally:
        if backend:
            try:
                backend.stdin.close()
            except BrokenPipeError:
                pass
            try:
                backend.wait(timeout=4)
            except subprocess.TimeoutExpired:
                backend.kill()
                backend.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mac", action="append", default=[], help="allowed Mac profile (repeatable)")
    options = parser.parse_args()
    if any(not name.strip() for name in options.mac):
        parser.error("Expected a named Mac profile")
    if not options.mac:
        os.execv(sys.executable, [sys.executable, str(DESKTOP)])
    spec = importlib.util.spec_from_file_location("desktop_mcp", DESKTOP)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    serve(module, options.mac, "bookscreen")

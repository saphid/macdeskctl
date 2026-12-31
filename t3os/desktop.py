#!/usr/bin/env python3
"""Opt-in Macdeskctl adapter for T3OS desktop_mcp.py. No changes to the system copy."""

import argparse
import copy
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import threading
from pathlib import Path

spec = importlib.util.spec_from_file_location("visual", Path(__file__).with_name("visual.py"))
visual = importlib.util.module_from_spec(spec)
spec.loader.exec_module(visual)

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
} | visual.EXTRA
GUIDE = """
Use host=linux for this thread's Linux desktop. For a shared Mac, pass its exact profile as host
on EVERY observation and action. Take a screenshot, confirm screen_info and warn before
input. A Mac is never a private Linux display. Use the latest full screenshot coordinates.
Check the effect of input before continuing. Never retry an uncertain action blindly.
OCR, text targeting, region captures and waits work on both. No remote launch, open_url or windows."""


def catalog(desktop, hosts):
    tools = []
    definitions = {name: entry[1] for name, entry in desktop.TOOLS.items()}
    definitions.update({schema["name"]: schema for schema in visual.schemas()})
    for name, original in definitions.items():
        schema = copy.deepcopy(original)
        if name == "screenshot":
            schema["inputSchema"]["properties"]["region"] = visual.REGION
        if not hosts:
            tools.append(schema)
            continue
        schema["inputSchema"]["required"].append("host")
        schema["inputSchema"]["properties"]["host"] = {"type": "string", "enum": ["linux"]}
        if name in SHARED:
            schema["inputSchema"]["properties"]["host"] = {
                "type": "string",
                "enum": ["linux", *hosts],
                "description": "Choose linux or the exact shared Mac profile.",
            }
            note = {
                "screen_info": "For a Mac returns desktop name and dimensions, no DISPLAY.",
                "screenshot": "Optional region uses the full screenshot grid. Mac images have their own scale and no T3OS bar.",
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
        keys = re.sub(r"\s*\+\s*", "+", a["keys"].strip())
        if not keys or len(keys.split()) != 1:
            raise ValueError("Use one Mac chord at a time.")
        aliases = {
            "prior": "pageup",
            "next": "pagedown",
            "kp_enter": "enter",
            "control_l": "ctrl",
            "shift_l": "shift",
            "alt_l": "alt",
            "super_l": "cmd",
            "slash": "/",
            "period": ".",
        }
        a = {"combo": "+".join(aliases.get(k.lower(), k) for k in keys.split("+"))}
    elif name == "scroll":
        direction, steps = a.pop("direction", "down"), a.pop("amount", 3)
        if direction not in ("up", "down") or type(steps) is not int or not 1 <= steps <= 100:
            raise ValueError("Use up or down with 1–100 steps on Mac.")
        a["dy"] = steps if direction == "down" else -steps
    elif name == "type_text":
        a["text"] = a["text"].replace("\r\n", "\n")
    return {"name": name, "arguments": dict(a, host=host)}


INPUT = {
    "click",
    "move",
    "drag",
    "key",
    "type_text",
    "scroll",
    "launch",
    "open_url",
    "pointer",
    "key_down",
    "key_up",
    "click_text",
}


class Request:
    def __init__(self):
        self.stopped = threading.Event()
        self.child = None
        self.lock = threading.Lock()

    def cancel(self):
        self.stopped.set()
        with self.lock:
            if self.child is not None:
                self.child.terminate()

    def remote(self, executable, action):
        args = action["arguments"].copy()
        host = args.pop("host")
        # 'call' attaches to the same persistent per-profile session as MCP.
        # One disposable CLI process per call keeps cancellation local to the request.
        with self.lock:
            if self.stopped.is_set():
                raise RuntimeError("Cancelled")
            self.child = subprocess.Popen(
                [executable, host, "call", action["name"]],
                stdin=subprocess.PIPE,
                env={k: v for k, v in os.environ.items() if k not in ("MACDESKCTL_HOST", "BOOKSCREEN_HOST")},
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
            )
        try:
            out, err = self.child.communicate(json.dumps(args).encode(), timeout=105)
        except subprocess.TimeoutExpired:
            self.child.kill()
            self.child.wait()
            raise RuntimeError("Mac timed out. Inspect before retrying input.") from None
        if self.child.returncode:
            raise RuntimeError(err.decode(errors="replace").strip()[:240] or "Mac session interrupted")
        return json.loads(out)


def serve(desktop, hosts, executable):
    pending = {}
    guard = threading.Lock()
    local_input = threading.Lock()
    schemas = {t["name"]: t for t in catalog(desktop, hosts)}

    def failure(rid, message):
        desktop.send(
            {
                "jsonrpc": "2.0",
                "id": rid,
                "result": {"isError": True, "content": [{"type": "text", "text": message}]},
            }
        )

    def call(rid, params, job, locked):
        try:
            name = params["name"]
            args = params.get("arguments")
            if args is None:
                args = {}
            schema = schemas[name]["inputSchema"]
            if (
                not isinstance(args, dict)
                or set(args) - set(schema["properties"])
                or not all(k in args for k in schema["required"])
            ):
                raise ValueError("Unexpected or missing arguments. No action sent.")
            # Optional nulls mean omitted. Never discard an unknown host field.
            args = {k: v for k, v in args.items() if v is not None or k in schema["required"]}
            if any(args[k] is None for k in schema["required"]):
                raise ValueError("Required arguments may not be null.")
            if job.stopped.is_set():
                return
            if hosts and args.get("host") == "linux":
                args = dict(args)
                del args["host"]
            if "host" in args:
                action = translate(name, args, hosts)
                if name == "wait":
                    job.stopped.wait(min(30, max(0, args.get("seconds", 1))))
                    result = {"content": desktop.content("ok")}
                else:
                    result = job.remote(executable, action)
            else:
                if hasattr(desktop, "calling"):
                    desktop.calling.id = rid
                if name in visual.EXTRA or (name == "screenshot" and "region" in args):
                    value = visual.perform(desktop, name, args, job.stopped)
                else:
                    value = desktop.TOOLS[name][0](**args)
                result = {"content": desktop.content(value)}
        except Exception as error:  # noqa: BLE001 - native tools report failures as MCP results
            result = {"isError": True, "content": desktop.content(str(error))}
        finally:
            if locked:
                local_input.release()
            with guard:
                pending.pop(rid, None)
                if hasattr(desktop, "cancelled"):
                    desktop.cancelled.discard(rid)
        # A client may send the next command as soon as it sees this response.
        if not job.stopped.is_set():
            desktop.send({"jsonrpc": "2.0", "id": rid, "result": result})

    try:
        for line in sys.stdin:
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            if not isinstance(msg, dict):
                continue
            rid, method, params = msg.get("id"), msg.get("method"), msg.get("params", {})
            if params is None:
                params = {}
            if not isinstance(params, dict):
                if type(rid) in (int, str):
                    desktop.send(
                        {
                            "jsonrpc": "2.0",
                            "id": rid,
                            "error": {"code": -32602, "message": "Expected an object for params"},
                        }
                    )
                continue
            if method == "notifications/cancelled":
                key = params.get("requestId")
                with guard:
                    if type(key) in (int, str) and key in pending:
                        if hasattr(desktop, "cancelled"):
                            desktop.cancelled.add(key)
                        pending[key].cancel()
                continue
            if type(rid) not in (int, str):
                continue
            if method == "tools/call":
                meta = params.get("_meta") or {}
                if isinstance(meta, dict) and meta.get("threadId") and not desktop.session["key"]:
                    desktop.session["key"] = re.sub(r"[^A-Za-z0-9-]", "", str(meta["threadId"]))[:64]
                with guard:
                    if rid in pending or len(pending) >= 24:
                        failure(rid, "Duplicate ID or too many outstanding calls")
                        continue
                    args = params.get("arguments") or {}
                    locked = False
                    if (
                        isinstance(args, dict)
                        and isinstance(params.get("name"), str)
                        and params["name"] in INPUT
                        and (not hosts or args.get("host") == "linux")
                    ):
                        locked = local_input.acquire(blocking=False)
                        if not locked:
                            failure(rid, "Linux desktop is busy. Check focus before sending more input.")
                            continue
                    pending[rid] = job = Request()
                threading.Thread(target=call, args=(rid, params, job, locked), daemon=True).start()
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
                    "serverInfo": {"name": "desktop", "version": "2"},
                    "instructions": info
                    + (
                        GUIDE + "\nMac profiles: " + ", ".join(hosts)
                        if hosts
                        else "\nLinux only. Use macdeskctl for a shared Mac. OCR, crops and visual waits are available here."
                    ),
                }
            elif method == "tools/list":
                result = {"tools": list(schemas.values())}
            elif method == "ping":
                result = {}
            else:
                desktop.send(
                    {"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": "Unknown method"}}
                )
                continue
            desktop.send({"jsonrpc": "2.0", "id": rid, "result": result})
    finally:
        with guard:
            for rid, job in pending.items():
                if hasattr(desktop, "cancelled"):
                    desktop.cancelled.add(rid)
                job.cancel()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mac", action="append", default=[], help="allowed Mac profile (repeatable)")
    parser.add_argument(
        "--linux-only", action="store_true", help="Local T3OS tools with visual extensions, no remote actions"
    )
    options = parser.parse_args()
    if options.linux_only and options.mac:
        parser.error("Choose Linux only or opt-in mixed mode")
    options.mac = list(dict.fromkeys(options.mac))
    if not options.mac and not options.linux_only:
        os.execv(sys.executable, [sys.executable, str(DESKTOP)])
    if any(
        not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_.-]*", name)
        or name in ("mcp", "hosts", "sessions", "connect", "disconnect", "local", "linux")
        for name in options.mac
    ):
        parser.error("Expected a named remote Mac profile")
    spec = importlib.util.spec_from_file_location("desktop_mcp", DESKTOP)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    executable = next(
        (
            str(p)
            for p in (Path.home() / ".local/bin/macdeskctl", Path.home() / ".local/bin/bookscreen")
            if p.is_file()
        ),
        None,
    )
    serve(module, options.mac, executable or shutil.which("macdeskctl") or "bookscreen")

"""Visual tools for one T3OS display. All image data stays in memory."""

import io
import json
import os
import subprocess
import time

OCR = {"text", "find", "click_text", "wait_text", "wait_gone"}
EXTRA = OCR | {"wait_for_change", "pointer", "key_down", "key_up"}
REGION = {
    "type": "object",
    "properties": {
        k: {"type": "integer", "minimum": 0 if k in ("x", "y") else 1} for k in ("x", "y", "width", "height")
    },
    "required": ["x", "y", "width", "height"],
    "additionalProperties": False,
}


def schemas():
    for name, desc in {
        "text": "Read visible lines locally with OCR and return full screenshot coordinates.",
        "find": "Find visible OCR lines containing text.",
        "click_text": "Click one unique exact OCR line for an ordinary control. Check the result.",
        "wait_text": "Wait for visible text.",
        "wait_gone": "Wait for text to disappear.",
        "wait_for_change": "Wait for changed pixels and then a stable image, optionally in a region.",
        "pointer": "Move with a mouse button mask. Left 1, middle 2, right 4, release 0.",
        "key_down": "Hold one key. Pair with key_up.",
        "key_up": "Release one held key.",
    }.items():
        props = {}
        if name in OCR - {"text"}:
            props["text"] = {"type": "string", "minLength": 1}
        if name in ("key_down", "key_up"):
            props["key"] = {"type": "string"}
        if name == "pointer":
            props = {k: {"type": "integer", "minimum": 0} for k in ("x", "y", "mask")}
            props["mask"]["maximum"] = 7
        required = list(props)
        if name.startswith("wait"):
            props["timeout_ms"] = {"type": "integer", "minimum": 0, "maximum": 60000}
        if name == "wait_for_change":
            props["settle_ms"] = {"type": "integer", "minimum": 0, "maximum": 5000}
            props["region"] = REGION
        yield {
            "name": name,
            "description": desc,
            "inputSchema": {"type": "object", "properties": props, "required": required},
        }


def lines(data):
    rows = {}
    for raw in data.splitlines():
        c = raw.split("\t", 11)
        if len(c) != 12 or c[0] != "5" or not c[-1].strip():
            continue
        x, y, w, h = map(int, c[6:10])
        rows.setdefault(tuple(c[1:5]), []).append((x, y, x + w, y + h, c[11], float(c[10]) / 100))
    return [
        {
            "text": " ".join(v[4] for v in row),
            "x": (min(v[0] for v in row) + max(v[2] for v in row)) // 2,
            "y": (min(v[1] for v in row) + max(v[3] for v in row)) // 2,
            "confidence": min(v[5] for v in row),
        }
        for row in rows.values()
    ]


def crop(image, region):
    if region is None:
        return image
    x, y, w, h = (region[k] for k in ("x", "y", "width", "height"))
    if (
        not all(type(v) is int for v in (x, y, w, h))
        or min(x, y) < 0
        or min(w, h) < 1
        or x + w > image.width
        or y + h > image.height
    ):
        raise ValueError("Region outside this desktop")
    return image.crop((x, y, x + w, y + h))


def png(image):
    data = io.BytesIO()
    image.save(data, "PNG", compress_level=1)
    return data.getvalue()


def checked_hit(matches, old, new):
    if len(matches) != 1 or matches[0]["confidence"] < 0.5:
        raise ValueError("Need one confident exact line. Inspect a screenshot.")
    x, y = matches[0]["x"], matches[0]["y"]
    box = (x - 80, y - 16, x + 80, y + 16)
    if old.size != new.size or old.crop(box).tobytes() != new.crop(box).tobytes():
        raise ValueError("Target changed during recognition. Inspect a new screenshot.")
    return x, y


def observe(desktop, name, args, cancel):
    from PIL import Image

    # Preserve the native thread binding and detect a replaced display.
    state = None if desktop.SHARED_DISPLAY else desktop.current()

    def check():
        if cancel.is_set():
            raise RuntimeError("Cancelled")
        if state is not None and state != desktop.current():
            raise RuntimeError("Display changed, inspect again")

    def frame():
        check()
        item = desktop.screenshot()
        if isinstance(item, list):
            item = item[0]
        check()
        return crop(Image.open(io.BytesIO(item.data)).convert("RGB"), args.get("region"))

    if name == "screenshot":
        image = frame()
        region = args["region"]
        return [
            desktop.Image(png(image)),
            f"Crop origin ({region['x']}, {region['y']}). Add this offset before input.",
        ]
    query = args.get("text", "").strip().casefold()
    if name in OCR - {"text"} and not query:
        raise ValueError("Missing text")
    timeout = min(60, max(0, args.get("timeout_ms", 5000) / 1000))
    deadline = time.monotonic() + timeout
    previous = None
    changed = None
    while True:
        image = frame()
        if name == "wait_for_change":
            pixels = image.tobytes()
            if previous is not None and pixels != previous:
                changed = time.monotonic()
            if changed is not None and time.monotonic() - changed >= min(
                5, max(0, args.get("settle_ms", 300) / 1000)
            ):
                return "changed and settled"
            previous = pixels
            if time.monotonic() >= deadline:
                return "changed but not settled" if changed else "no change"
        else:
            if image.getbbox() is None:
                raise RuntimeError("Black frame, inspect display")
            result = subprocess.run(
                ["tesseract", "stdin", "stdout", "--psm", "11", "tsv"],
                input=png(image),
                env={**os.environ, "OMP_THREAD_LIMIT": "2"},
                capture_output=True,
                check=True,
                timeout=15,
            )
            hits = lines(result.stdout.decode())
            matches = [v for v in hits if query in v["text"].casefold()]
            if name == "click_text":
                exact = [v for v in matches if query == v["text"].strip().casefold()]
                x, y = checked_hit(exact, image, frame())
                check()
                return desktop.click(x, y)
            if name in ("text", "find") or bool(matches) == (name == "wait_text"):
                return json.dumps(matches, ensure_ascii=False)
            if time.monotonic() >= deadline:
                raise TimeoutError("Text condition timed out")
        cancel.wait(0.15 if name == "wait_for_change" else 0.25)


def perform(desktop, name, args, cancel):
    if name in {"key_down", "key_up"}:
        import re

        key = args["key"]
        if not re.fullmatch("[a-zA-Z0-9_]+", key):
            raise ValueError("Expected one X11 key name")
        if cancel.is_set():
            raise RuntimeError("Cancelled")
        desktop.run("xdotool", name.replace("_", ""), "--", key)
        return "ok"
    if name == "pointer":
        x, y, mask = (args[k] for k in ("x", "y", "mask"))
        width, height = map(int, desktop.run("xdotool", "getdisplaygeometry").split())
        if not all(type(n) is int for n in (x, y, mask)) or not (
            0 <= x < width and 0 <= y < height and 0 <= mask <= 7
        ):
            raise ValueError("Invalid coordinates or mask")
        if cancel.is_set():
            raise RuntimeError("Cancelled")
        buttons = [
            word for i in range(3) for word in ("mousedown" if mask & (1 << i) else "mouseup", str(i + 1))
        ]
        desktop.mouse(x, y, *buttons)
        return "ok"
    return observe(desktop, name, args, cancel)

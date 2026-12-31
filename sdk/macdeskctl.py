"""Standard-library client for a controller running the Macdeskctl executable."""
import base64
import json
import os
import subprocess


class Mac:
    def __init__(self, host, executable="macdeskctl"):
        self.host = host
        self.executable = executable

    def call(self, action, **arguments):
        result = subprocess.run([self.executable, self.host, "call", action],
                                input=json.dumps(arguments), text=True,
                                env={k:v for k,v in os.environ.items() if k not in ("MACDESKCTL_HOST","BOOKSCREEN_HOST")},
                                capture_output=True, timeout=105)
        if result.returncode:
            raise RuntimeError(result.stderr.strip() or "Macdeskctl disconnected")
        return json.loads(result.stdout)["content"]

    def screenshot(self, **options):
        return base64.b64decode(self.call("screenshot", **options)[0]["data"], validate=True)

    def find(self, text, **options):
        return json.loads(self.call("find", text=text, **options)[0]["text"])

    def click(self, x, y):
        return self.call("click", x=x, y=y)

    def frames(self, fps=5, count=None):
        import time
        if not 0 < fps <= 20:
            raise ValueError("fps must be between 0 and 20")
        while count is None or count > 0:
            start = time.monotonic()
            yield self.screenshot()
            if count is not None:
                count -= 1
            if count != 0:
                time.sleep(max(0, 1 / fps - (time.monotonic() - start)))

    def disconnect(self):
        return self.call("disconnect")

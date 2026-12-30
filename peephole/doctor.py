"""Offline installation check. No login lookup, network or desktop access."""
from pathlib import Path
import os
import hashlib
import json
import platform
import subprocess
import sys
from book_config import ConfigError, configured_items

root = Path(__file__).resolve().parent
home = Path.home()


def files():
    paths = {name: root / name for name in (
        "peephole", "launch.py", "keychain.py", "verify.py", "book_config.py", "doctor.py", "seed")}
    paths["launcher"] = home / ".local/bin/peephole-book"
    paths["skill"] = home / ".agents/skills/peephole/SKILL.md"
    return paths


def hashes(paths):
    return {name: hashlib.sha256(path.read_bytes()).hexdigest() if path.is_file() else None
            for name, path in paths.items()}


def drift(expected, actual):
    return [name for name in actual if not actual[name] or actual[name] != expected.get(name)]


def main():
    issues = []
    try:
        expected = json.loads((root / "installed.json").read_text())
        for name in drift(expected, hashes(files())):
            issues.append(f"Changed or missing installed file: {name}")
    except (OSError, ValueError):
        issues.append("Missing or invalid installation manifest")
    try:
        configured_items()
    except ConfigError as error:
        issues.append(str(error))
    for file in (home / ".local/bin/op-agent", home / ".local/bin/peephole-book",
                 root / "peephole"):
        if not file.is_file() or not os.access(file, os.X_OK):
            issues.append(f"Missing executable {file}")
    if not (home / ".agents/skills/peephole/SKILL.md").is_file():
        issues.append("Peephole skill is missing")
    if not issues:
        try:
            result = subprocess.run([root / "peephole", "-V"], check=True,
                                    capture_output=True, text=True, timeout=5)
            if result.stdout.strip() != "peephole 0.1.0":
                issues.append("Unexpected Peephole version")
        except (OSError, subprocess.SubprocessError):
            issues.append("Peephole failed to launch")
    if issues:
        print("\n".join(issues), file=sys.stderr)
        return 1
    print(f"{platform.node()} ({platform.machine()}) | Peephole 0.1.0 | local files OK (T3 registration checked separately)")
    return 0


if __name__ == "__main__":
    sys.exit(main())

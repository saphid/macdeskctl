"""Offline installation check. No login lookup, network or desktop access."""
from pathlib import Path
import os
import platform
import subprocess
import sys
from book_config import ConfigError, configured_items

root = Path(__file__).resolve().parent
home = Path.home()


def main():
    issues = []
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
    if not (root / "discovery.json").is_file():
        issues.append("Missing discovery snapshot")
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
    print(f"{platform.node()} ({platform.machine()}) | Peephole 0.1.0 | local setup OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())

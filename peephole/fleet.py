"""Read sanitized environment MCP server records from stdin, or install local routing."""
import json
from pathlib import Path
import sys

BOOKS = ("forgebook", "corebook", "relaybook")


def compare(records):
    issues = []
    for host in BOOKS:
        row = records.get(host)
        if not row:
            issues.append(f"{host}: missing environment")
            continue
        for target in BOOKS:
            name = "peephole_" + target
            server = row.get("servers", {}).get(name, {})
            expected = {"enabled": True, "command": row["home"] + "/.local/bin/peephole-book",
                        "args": [target]}
            for field, value in expected.items():
                if server.get(field) != value:
                    issues.append(f"{host}/{name}: check {field}")
    return issues


def install_route(path, rule):
    if not path.is_file():
        raise SystemExit(f"Missing host facts at {path}")
    text = path.read_text()
    prefix = "- **Mac desktop control**"
    lines = text.splitlines(keepends=True)
    for i, line in enumerate(lines):
        if line.startswith(prefix):
            lines[i] = rule
            break
    else:
        lines.append("\n" + rule)
    new = "".join(lines)
    if new != text:
        path.write_text(new)


if __name__ == "__main__":
    if sys.argv[1:] == ["--install-route"]:
        install_route(Path.home()/".local/share/agent-operating-standard/host-facts.md",
                      Path(__file__).with_name("routing.md").read_text())
    else:
        errors = compare(json.load(sys.stdin))
        print("\n".join(errors) or "All nine environment registrations match")
        sys.exit(bool(errors))

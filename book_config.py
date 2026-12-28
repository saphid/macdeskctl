"""Read per-Mac item references. Never read or persist login values here."""
import ast
import json
import os
from pathlib import Path
import re
import tempfile

BOOKS = ("forgebook", "corebook", "relaybook")


class ConfigError(ValueError):
    pass


def validate(items):
    if (not isinstance(items, dict) or set(items) != set(BOOKS)
            or not all(isinstance(v, str) and re.fullmatch("[a-z2-7]{26}", v)
                       for v in items.values()) or len(set(items.values())) != 3):
        raise ConfigError("Expected a distinct 1Password item ID for each Book")
    return items


def configured_items():
    path = Path.home() / ".config/bookscreen/items.json"
    try:
        return validate(json.loads(path.read_text()))
    except (OSError, ValueError) as exc:
        raise ConfigError(f"Check {path} or run book_config.py to migrate an old installation") from exc


def migrate():
    home = Path.home()
    path = home / ".config/bookscreen/items.json"
    if path.exists():
        return configured_items()
    candidates = []
    for name in ("peephole/launch.py", "bookscreen/bookscreen"):
        old = home / ".local/share" / name
        if not old.is_file():
            continue
        for node in ast.parse(old.read_text()).body:
            if (isinstance(node, ast.Assign) and isinstance(node.value, ast.Dict)
                    and any(isinstance(t, ast.Name) and t.id == "ITEMS" for t in node.targets)):
                candidates.append(validate(ast.literal_eval(node.value)))
    if not candidates:
        return configured_items()
    if any(other != candidates[0] for other in candidates):
        raise ConfigError("Installed clients disagree on item IDs. Check the local configuration.")
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    with tempfile.NamedTemporaryFile(dir=path.parent, mode="w") as tmp:
        json.dump(candidates[0], tmp, indent=2)
        tmp.flush()
        os.link(tmp.name, path)
    return configured_items()


if __name__ == "__main__":
    try:
        migrate()
    except (OSError, ValueError, SyntaxError) as exc:
        raise SystemExit(str(exc))
    print("Bookscreen configuration OK")

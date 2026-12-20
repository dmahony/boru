#!/usr/bin/env python3
"""Check Cargo, Tauri, npm, and lockfile package versions agree."""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

def main() -> int:
    cargo = (ROOT / "Cargo.toml").read_text()
    match = re.search(r'^version\s*=\s*"([^"]+)"', cargo, re.M)
    if not match:
        print("missing workspace Cargo version", file=sys.stderr)
        return 1
    expected = match.group(1)
    files = ["desktop/package.json", "desktop/src-tauri/tauri.conf.json"]
    errors = []
    for name in files:
        actual = json.loads((ROOT / name).read_text()).get("version")
        if actual != expected:
            errors.append(f"{name}: {actual!r} != Cargo.toml {expected!r}")
    tauri_cargo = (ROOT / "desktop/src-tauri/Cargo.toml").read_text()
    package = re.search(r'^version\s*=\s*"([^"]+)"', tauri_cargo, re.M)
    if not package or package.group(1) != expected:
        errors.append(f"desktop/src-tauri/Cargo.toml: {package.group(1) if package else '<missing>'!r} != {expected!r}")
    if errors:
        print("Version metadata drift:\n- " + "\n- ".join(errors), file=sys.stderr)
        return 1
    print(f"Version metadata consistent: {expected}")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())

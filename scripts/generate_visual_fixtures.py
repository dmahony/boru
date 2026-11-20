#!/usr/bin/env python3
"""Create deterministic, redacted Boru operator fixtures outside the checkout.

Usage: python3 scripts/generate_visual_fixtures.py [output-root]
Default: ~/boru-visual-fixtures. Re-running replaces only that root.
"""
import json
import shutil
import sys
from pathlib import Path

ROOT = Path(sys.argv[1]).expanduser() if len(sys.argv) > 1 else Path.home() / "boru-visual-fixtures"
if ROOT.resolve().is_relative_to(Path.cwd().resolve()):
    raise SystemExit(f"Refusing to generate fixtures inside checkout: {ROOT}")

PEERS = {
    "peer-a": ("Demo Peer A", "synthetic-identity-a"),
    "peer-b": ("Demo Peer B", "synthetic-identity-b"),
    "peer-c": ("Demo Peer C", "synthetic-identity-c"),
}
MESSAGES = [
    {"from": "peer-a", "text": "Synthetic hello from peer A.", "at": "2030-01-01T12:00:00Z"},
    {"from": "peer-b", "text": "Synthetic reply with a sample attachment.", "at": "2030-01-01T12:01:00Z"},
]

def dump(path: Path, value: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")

shutil.rmtree(ROOT, ignore_errors=True)
for count in (2, 3):
    scenario = ROOT / f"{count}-peer"
    for peer_id in list(PEERS)[:count]:
        label, identity = PEERS[peer_id]
        profile = scenario / peer_id
        dump(profile / "fixture-profile.json", {
            "fixture_only": True,
            "warning": "Synthetic fixture; not a Boru cryptographic identity or importable profile.",
            "display_name": label,
            "identity_placeholder": identity,
            "friends": [{"peer": other, "identity_placeholder": PEERS[other][1]}
                        for other in list(PEERS)[:count] if other != peer_id],
            "sample_chat": MESSAGES,
            "sample_files": [{"name": "demo-notes.txt", "content": "Synthetic file fixture.\n"}],
            "flows": ["send", "receive", "delivery", "file-transfer", "share", "call", "tunnel"],
        })
        (profile / "README.txt").write_text(
            "DISPOSABLE REDACTED FIXTURE ONLY. Contains no private keys/tokens and is not loadable by Boru.\n",
            encoding="utf-8")
print(f"created deterministic redacted fixtures at {ROOT}")

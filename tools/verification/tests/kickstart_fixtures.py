"""Synthetic firmware for isolated verification tool tests."""

import json
from pathlib import Path


ROM_PATH = Path("tests/kickstarts/kickstart-1.3.rom")
ROM_BYTES = 262144
MATCHING_ROM = b"a" * ROM_BYTES
ALTERED_ROM = b"b" + MATCHING_ROM[1:]
EXPECTED_DIGEST = "dd3dde87623d9a6b354c68c943d189c89c63652d945e7bbdf0986cae91a49521"


def write_manifest(root):
    manifest = (root / ROM_PATH).with_name("manifest.json")
    manifest.parent.mkdir(parents=True, exist_ok=True)
    manifest.write_text(json.dumps({
        ROM_PATH.as_posix(): {"bytes": ROM_BYTES, "sha256": EXPECTED_DIGEST},
    }), encoding="utf-8")
    return manifest

"""Check native compiler argument and artifact receipt validation."""

import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from tools import native_pgo


SETTINGS = {"target": "x86_64-pc-windows-msvc", "compiler": {"release": "fixture release"},
            "rustflags": ["-C", "link-arg=/STACK:8388608"], "linker": None}


class NativePgoTests(unittest.TestCase):
    def test_ordinary_native_build_selects_optimized_artifact_without_a_profile(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        source = {"revision": "a" * 40, "worktree_sha256": "b" * 64}
        binary = root / "amiga-studio.exe"
        binary.write_bytes(b"fixture application")
        lockfile = root / "Cargo.lock"
        lockfile.write_bytes(b"fixture Cargo lock")
        with (patch.object(native_pgo, "cargo_settings", return_value=dict(SETTINGS)),
              patch.object(native_pgo, "source_identity", return_value=source)):
            build = native_pgo.prepare_native_build(root, package="gui", kind="bin", name="amiga-studio",
                                                    cargo_profile="release", environment={"RUSTC_WRAPPER": "fixture"})
            self.assertEqual(build.environment, {"RUSTC_WRAPPER": "fixture", "CARGO_PROFILE_RELEASE_LTO": "off",
                                                 "CARGO_ENCODED_RUSTFLAGS": "-C\x1flink-arg=/STACK:8388608"})
            artifact = {"reason": "compiler-artifact", "target": {"name": "amiga-studio", "kind": ["bin"]},
                        "features": [], "executable": str(binary), "profile": {"opt_level": "3"}}
            self.assertEqual(native_pgo.cargo_artifact(json.dumps(artifact), build.settings), artifact)
            self.assertEqual(build.artifact_identity(binary, artifact["profile"]), {
                "sha256": native_pgo.sha256(binary), "cargo_lock_sha256": native_pgo.sha256(lockfile),
                "profile": {"opt_level": "3"}, "lto": "off", "pgo": {
                    "mode": "off", "profile_sha256": None,
                    "settings": {**SETTINGS, "lto": "off", "artifact": {
                        "package": "gui", "kind": "bin", "name": "amiga-studio", "cargo_profile": "release",
                        "features": [],
                    }},
                },
            })
            for profile in (None, {}, {"opt_level": "0"}):
                with self.subTest(profile=profile), self.assertRaisesRegex(ValueError, "optimization level 3"):
                    native_pgo.cargo_artifact(json.dumps({**artifact, "profile": profile}), build.settings)
            with self.assertRaisesRegex(ValueError, "unexpected features"):
                native_pgo.cargo_artifact(json.dumps({**artifact, "features": ["final"]}), build.settings)

    def test_native_final_checks_link_flags_on_the_selected_artifact(self):
        flag = "profile-use=D:/fixture data/used.profdata"
        selected = f"Running `rustc --crate-name amiga_studio --emit=dep-info,link -C lto=fat -C {flag}`"
        other = selected.replace("amiga_studio", "other_artifact")
        native_pgo.pgo_link_arguments(f"{other}\n{selected}", "amiga-studio", flag)
        for changed, diagnostic in (
            (selected.replace("lto=fat", "lto=thin"), "FatLTO"),
            (selected.replace("used.profdata", "other.profdata"), "intended PGO path"),
            (other, "one compiler link invocation"),
        ):
            with self.subTest(diagnostic=diagnostic), self.assertRaisesRegex(ValueError, diagnostic):
                native_pgo.pgo_link_arguments(changed, "amiga-studio", flag)

    def test_native_build_rejects_conflicting_compiler_overrides(self):
        for flags in (["-C", "profile-use=fixture"], ["-Clto=thin"], ["--codegen=linker-plugin-lto"]):
            with self.subTest(flags=flags), self.assertRaisesRegex(ValueError, "Remove custom LTO and PGO"):
                native_pgo.native_environment({}, {"rustflags": flags}, "release", "off")

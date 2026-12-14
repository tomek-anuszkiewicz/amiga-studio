"""Check provisional profile selection in an isolated checkout."""

import gzip
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from tools import native_pgo


class NativePgoTests(unittest.TestCase):
    def test_provisional_profile_does_not_change_the_active_manifest(self):
        build = {"package": "gui", "kind": "bin", "name": "amiga-studio", "cargo_profile": "release"}
        settings = {"target": "x86_64-pc-windows-msvc", "compiler": {}, "rustflags": [], "linker": None}
        active = b"accepted profile"
        candidate = b"new training result"
        active_digest = hashlib.sha256(active).hexdigest()
        candidate_digest = hashlib.sha256(candidate).hexdigest()

        with tempfile.TemporaryDirectory() as temporary, patch.object(
            native_pgo, "cargo_settings", return_value=dict(settings),
        ):
            root = Path(temporary).resolve()
            environment = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
            environment.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
                               GIT_AUTHOR_NAME="Fixture", GIT_AUTHOR_EMAIL="fixture@example.invalid",
                               GIT_COMMITTER_NAME="Fixture", GIT_COMMITTER_EMAIL="fixture@example.invalid")

            def fixture_git(*args, input=None):
                return subprocess.check_output(
                    ["git", *args], cwd=root, env=environment, input=input, stderr=subprocess.PIPE,
                )

            fixture_git("init", "--quiet", "--template=")
            tree = fixture_git("mktree", input=b"").decode().strip()
            revision = fixture_git("commit-tree", tree, "-m", "Profile fixture")
            (root / ".git/HEAD").write_bytes(revision)
            (root / ".git/info").mkdir(exist_ok=True)
            (root / ".git/info/exclude").write_text("/.agent/tmp/\n", encoding="ascii")

            store = root / native_pgo.PROFILE_STORE
            store.mkdir(parents=True)
            (store / f"{active_digest}.profdata.gz").write_bytes(gzip.compress(active))
            manifest = store / "manifest.json"
            manifest_bytes = json.dumps({"schema": 1, "profiles": [{
                "format": "gzip", "size": len(active), "sha256": active_digest,
                "qualified_builds": [{**settings, "artifact": {**build, "features": []}}],
            }]}).encode()
            manifest.write_bytes(manifest_bytes)
            incoming = root / ".agent/tmp/new.profdata"
            incoming.parent.mkdir(parents=True)
            incoming.write_bytes(candidate)
            provisional = native_pgo.ProvisionalProfile(incoming, candidate_digest, len(candidate))

            replacement = native_pgo.prepare_native_pgo(
                root, **build, provisional_profiles={active_digest: provisional},
                environment={"RUSTC_WRAPPER": "sccache"},
            )
            self.assertEqual(replacement.profile_path.read_bytes(), candidate)
            self.assertEqual(replacement.profile_path.parent.name, candidate_digest)
            self.assertIn(f"profile-use={replacement.profile_path}", replacement.environment["CARGO_ENCODED_RUSTFLAGS"])
            self.assertEqual(replacement.environment["RUSTC_WRAPPER"], "")

            incoming.write_bytes(b"corrupt training data")
            with self.assertRaisesRegex(ValueError, "Native PGO profile size"):
                native_pgo.prepare_native_pgo(
                    root, **build, provisional_profiles={active_digest: provisional},
                )
            self.assertEqual(manifest.read_bytes(), manifest_bytes)
            self.assertEqual(native_pgo.prepare_native_pgo(root, **build)
                             .profile_path.read_bytes(), active)

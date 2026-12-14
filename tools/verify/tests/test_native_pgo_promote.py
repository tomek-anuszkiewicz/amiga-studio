"""Protect activation of a successful provisional profile for commit delivery."""

import gzip
from hashlib import sha256
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from native_pgo_promote import install
from performance_batch import REFRESH_DIRECTORY
from tools.native_pgo import PROFILE_STORE


class ProfilePromotionTests(unittest.TestCase):
    def test_only_the_verified_profile_replaces_the_active_selection(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            original = b"stored profile"
            replacement = b"verified replacement"
            old_digest = sha256(original).hexdigest()
            new_digest = sha256(replacement).hexdigest()
            source = {"revision": "a" * 40, "paths": {}}
            group_path = root / REFRESH_DIRECTORY / "matching-candidate"
            group_path.mkdir(parents=True)
            raw_profile = group_path / "emulator.profdata"
            raw_profile.write_bytes(replacement)
            provisional = {"path": raw_profile.relative_to(root).as_posix(), "sha256": new_digest,
                           "size": len(replacement)}
            training_record = group_path / "training.json"
            training_record.write_text(json.dumps({"status": "passed", "provisional": provisional}), encoding="utf-8")
            store = root / PROFILE_STORE
            store.mkdir(parents=True)
            (store / f"{old_digest}.profdata.gz").write_bytes(gzip.compress(original))
            manifest = store / "manifest.json"
            settings = {"target": "x86_64-pc-windows-msvc", "artifact": {"package": "machine_loop", "kind": "example"}}
            old = {"schema": 1, "profiles": [{"sha256": old_digest, "size": len(original), "format": "gzip",
                                                "qualified_builds": [settings]}]}
            manifest.write_text(json.dumps(old), encoding="utf-8")
            report_path = group_path / "performance.json"
            report_path.write_text("{}", encoding="utf-8")
            source_index = "candidate index"
            report = {
                "source": source, "candidate_index_sha256": source_index, "cases": [], "first_pass": {"cases": []},
                "pgo_refresh": {"profiles": [{
                    "active_sha256": old_digest, "qualified_builds": [settings], "candidate": source,
                    "provisional": provisional,
                    "training": {"recipe": "full-native-62", "case_count": 62, "status": "passed", "report": {
                        "path": training_record.relative_to(root).as_posix(),
                        "sha256": sha256(training_record.read_bytes()).hexdigest(),
                    }},
                }]},
            }
            with patch("native_pgo_promote.passed_candidate", return_value=(report, [], ())), patch(
                "native_pgo_promote.snapshot", return_value=source,
            ), patch("native_pgo_promote.staged_identity", return_value="different index"):
                with self.assertRaisesRegex(ValueError, "staged candidate changed"):
                    install(root, report_path)
            self.assertEqual(json.loads(manifest.read_bytes()), old)

            with patch("native_pgo_promote.passed_candidate", return_value=(report, [], ())), patch(
                "native_pgo_promote.snapshot", return_value=source,
            ), patch("native_pgo_promote.staged_identity", return_value=source_index):
                receipt = install(root, report_path)
            self.assertEqual(json.loads(manifest.read_bytes())["profiles"][0]["sha256"], new_digest)
            self.assertEqual(gzip.decompress((root / receipt["payloads"][0]["path"]).read_bytes()), replacement)
            self.assertEqual(receipt, json.loads((group_path / "native-pgo-installation.json").read_bytes()))

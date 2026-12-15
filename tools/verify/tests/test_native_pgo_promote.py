"""Protect activation of a successful provisional profile for commit delivery."""

from contextlib import redirect_stderr, redirect_stdout
import gzip
from hashlib import sha256
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import component_performance
import native_pgo_promote
from native_pgo_promote import install
import native_pgo_training
from commit_handoff import reference, snapshot
from fps import execution as fps_execution
from performance_batch import REFRESH_DIRECTORY, select_batch, staged_identity
from tools.native_pgo import FLAG_SEPARATOR, PROFILE_STORE, prepare_native_pgo


class ProfilePromotionTests(unittest.TestCase):
    def test_explicit_qualification_and_activation_start_without_a_compatible_profile(self):
        manifest_source = Path(__file__).resolve().parents[2] / "native_profiles" / "manifest.json"
        previous_settings = json.loads(manifest_source.read_bytes())["profiles"][0]["qualified_builds"]
        for scenario in ("absent", "incompatible", "partial", "same digest", "all usable"):
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary).resolve()
                self.initialize_candidate(root)
                store = root / PROFILE_STORE
                manifest = store / "manifest.json"
                compiler = {"release": "2.0.0", "commit-hash": "a" * 40, "LLVM version": "30.0.0"}
                settings = {**previous_settings[0], "compiler": compiler}
                del settings["artifact"]
                profile_content = b"newly trained provisional profile"
                previous_profile = profile_content if scenario == "same digest" else b"previous profile"
                existing = scenario != "absent"
                partial = scenario in ("partial", "same digest")
                current = [{**settings, "artifact": item["artifact"]} for item in previous_settings]
                retained = list(previous_settings)
                if partial:
                    retained.append(current[1])
                if scenario == "all usable":
                    retained.extend(current)
                previous = {"format": "gzip", "sha256": sha256(previous_profile).hexdigest(),
                            "size": len(previous_profile), "qualified_builds": retained}
                if existing:
                    store.mkdir(parents=True)
                    manifest.write_text(json.dumps({"schema": 1, "profiles": [previous]}), encoding="utf-8")
                    (store / f"{previous['sha256']}.profdata.gz").write_bytes(gzip.compress(previous_profile))
                profile, receipt = self.provisional_receipt(root, settings, previous_settings)
                old_manifest = manifest.read_bytes() if existing else None
                new_payload = store / f"{sha256(profile_content).hexdigest()}.profdata.gz"
                previous_payload = new_payload.read_bytes() if new_payload.exists() else None
                artifact_options = dict(package="gui", kind="bin", name="amiga-studio", cargo_profile="release")
                engine_options = dict(package="machine_loop", kind="example", name="mixed_load_fps",
                                      cargo_profile="release")
                builds = []

                def compile_cargo(arguments, **options):
                    environment = options["env"]
                    profile_flag = environment["CARGO_ENCODED_RUSTFLAGS"].split(FLAG_SEPARATOR)[-1]
                    self.assertTrue(profile_flag.startswith("profile-use="))
                    self.assertEqual(Path(profile_flag.removeprefix("profile-use=")).read_bytes(), profile.read_bytes())
                    self.assertEqual(arguments[arguments.index("--target") + 1], settings["target"])
                    output = Path(environment["CARGO_TARGET_DIR"])
                    output.mkdir(parents=True, exist_ok=True)
                    kind = next(kind for kind in ("bin", "example", "bench") if f"--{kind}" in arguments)
                    name = arguments[arguments.index(f"--{kind}") + 1]
                    features = arguments[arguments.index("--features") + 1].split(",") if "--features" in arguments else []
                    builds.append((arguments[arguments.index("-p") + 1], kind, name, tuple(features)))
                    binary = output / ("-".join((name, *features)) + ".exe")
                    binary.write_bytes(str(builds[-1]).encode())
                    row = {"reason": "compiler-artifact", "executable": str(binary),
                           "target": {"name": name, "kind": [kind]}, "features": features, "profile": {}}
                    return json.dumps(row)

                def compile_release(arguments, **options):
                    return subprocess.CompletedProcess(arguments, 0, stdout=compile_cargo(arguments, **options))

                with patch.object(native_pgo_promote, "REPO_ROOT", root), patch.object(
                    fps_execution, "REPO_ROOT", root,
                ), patch.object(component_performance, "REPO_ROOT", root), patch(
                    "tools.native_pgo.cargo_settings", side_effect=lambda *unused: dict(settings),
                ), patch.object(fps_execution, "command", side_effect=compile_cargo), patch.object(
                    component_performance, "checked_output", side_effect=compile_cargo,
                ), patch("tools.native_release.subprocess") as release_commands:
                    release_commands.run.side_effect = compile_release
                    if scenario == "all usable":
                        self.assert_invoke("--qualify", receipt, status=1, message="every verified build")
                        self.assertEqual(builds, [])
                        self.assertEqual(manifest.read_bytes(), old_manifest)
                        continue
                    with self.assertRaisesRegex(ValueError, "Cannot select|Expected one qualified"):
                        prepare_native_pgo(root, **artifact_options)
                    if partial:
                        active_engine = prepare_native_pgo(root, **engine_options)
                        self.assertEqual(active_engine.profile_path.read_bytes(), previous_profile)
                    training_report = receipt.with_name("training.json")
                    training_bytes = training_report.read_bytes()
                    training_report.write_bytes(training_bytes + b"\n")
                    self.assert_invoke("--qualify", receipt, status=1, message="matching complete native training record")
                    self.assertEqual(builds, [])
                    training_report.write_bytes(training_bytes)
                    self.assert_invoke("--qualify", receipt)
                    self.assertEqual(manifest.read_bytes() if manifest.exists() else None, old_manifest)
                    qualification = receipt.with_name("qualification.json")
                    report_bytes = qualification.read_bytes()
                    details = json.loads(report_bytes)
                    self.assertEqual(details["commit_verification"], "pending")
                    self.assertCountEqual(builds, [
                        (item["artifact"]["package"], item["artifact"]["kind"], item["artifact"]["name"],
                         tuple(item["artifact"]["features"])) for item in previous_settings
                    ])
                    executable = root / details["builds"][-1]["executable"]["path"]
                    original_executable = executable.read_bytes()
                    executable.write_bytes(b"changed executable")
                    self.assert_invoke("--activate", qualification, status=1,
                                       message="qualified native executable is missing or changed")
                    executable.write_bytes(original_executable)
                    qualification.write_text(json.dumps({**details, "builds": details["builds"][:-1]}), encoding="utf-8")
                    self.assert_invoke("--activate", qualification, status=1,
                                       message="does not cover the current build inventory")
                    qualification.write_bytes(report_bytes)
                    manifest.parent.mkdir(parents=True, exist_ok=True)
                    manifest.write_bytes(b"changed manifest")
                    self.assert_invoke("--activate", qualification, status=1,
                                       message="working files or staged candidate changed")
                    if existing:
                        manifest.write_bytes(old_manifest)
                    else:
                        manifest.unlink()
                    self.assertEqual(manifest.read_bytes() if manifest.exists() else None, old_manifest)
                    self.assertEqual(new_payload.read_bytes() if new_payload.exists() else None, previous_payload)
                    installation = qualification.with_name("native-pgo-installation.json")
                    if scenario in ("absent", "same digest", "partial"):
                        replace = Path.replace

                        def block_manifest(path, destination):
                            if scenario == "absent" and destination == new_payload:
                                with patch.object(Path, "replace", replace):
                                    self.assert_invoke("--activate", qualification, status=1,
                                                       message="Another native PGO installation is in progress")
                            if destination == manifest:
                                raise PermissionError("fixture blocked manifest replacement")
                            return replace(path, destination)

                        with patch.object(Path, "replace", block_manifest):
                            self.assert_invoke("--activate", qualification, status=1,
                                               message="fixture blocked manifest replacement")
                        self.assertEqual(manifest.read_bytes() if manifest.exists() else None, old_manifest)
                        self.assertEqual(new_payload.read_bytes() if new_payload.exists() else None, previous_payload)
                        self.assertFalse(installation.exists())
                    if scenario == "absent":
                        with patch.object(native_pgo_promote, "publish_report",
                                          side_effect=PermissionError("fixture blocked the receipt")):
                            self.assert_invoke("--activate", qualification, status=1,
                                               message="fixture blocked the receipt")
                        self.assertFalse(manifest.exists())
                        self.assertFalse(new_payload.exists())
                        self.assertFalse(installation.exists())
                    self.assert_invoke("--activate", qualification)
                    active = prepare_native_pgo(root, **artifact_options)
                    if partial:
                        self.assertEqual(prepare_native_pgo(root, **engine_options).profile_path, active.profile_path)
                    self.assertEqual(json.loads(installation.read_bytes())["manifest"], reference(root, manifest))

                self.assertEqual(active.profile_path.read_bytes(), profile.read_bytes())
                installed = json.loads(manifest.read_bytes())["profiles"]
                if scenario in ("incompatible", "partial"):
                    self.assertEqual(installed[:-1], [{**previous, "qualified_builds": previous_settings}])
                else:
                    self.assertEqual(len(installed), 1)
                self.assertCountEqual(installed[-1]["qualified_builds"],
                                      [*previous_settings, *current] if scenario == "same digest" else current)
                self.assertEqual(installed[-1]["sha256"], sha256(profile.read_bytes()).hexdigest())

    def assert_invoke(self, mode, report, *, status=0, message=None):
        output = io.StringIO()
        errors = io.StringIO()
        with redirect_stdout(output), redirect_stderr(errors):
            self.assertEqual(native_pgo_promote.main([mode, str(report)]), status, errors.getvalue())
        if message is not None:
            self.assertIn(message, errors.getvalue())

    @staticmethod
    def initialize_candidate(root):
        (root / ".gitignore").write_text(".agent/\n", encoding="utf-8")
        (root / "Cargo.lock").write_text("candidate lockfile", encoding="utf-8")
        for arguments in (("init", "--quiet"), ("add", "."),
                          ("-c", "user.name=PGO fixture", "-c", "user.email=pgo@example.invalid",
                           "commit", "--quiet", "-m", "Record candidate")):
            subprocess.run(["git", *arguments], cwd=root, check=True, capture_output=True)

    @staticmethod
    def provisional_receipt(root, settings, previous_settings):
        directory = root / native_pgo_training.TRAINING_ROOT / "run-fixture"
        directory.mkdir(parents=True)
        profile = directory / "emulator.profdata"
        profile.write_bytes(b"newly trained provisional profile")
        provisional = {**reference(root, profile), "size": profile.stat().st_size}
        cases = [{"case_id": case.id, "backend": case.backend}
                 for backend in ("fps", "component")
                 for case in select_batch(backend=backend) if case.platform == "native"]
        trained = [{**settings, "artifact": item["artifact"]} for item in previous_settings
                   if item["artifact"]["package"] != "gui" or item["artifact"]["features"] == ["fps-benchmark"]]
        source = snapshot(root)
        index = staged_identity(root)
        llvm_profdata = {"name": "llvm-profdata.exe", "sha256": "f" * 64}
        training = directory / "training.json"
        training.write_text(json.dumps({
            "schema": 1, "status": "passed", "recipe": native_pgo_training.RECIPE, "cases": cases,
            "counts": native_pgo_training.RECIPE_COUNTS, "active_sha256": None, "candidate": source,
            "candidate_index_sha256": index, "target": settings["target"], "compiler": settings["compiler"],
            "llvm_profdata": llvm_profdata, "provisional": provisional,
            "artifacts": [{"pgo": {"mode": "profile-generate", "profile_sha256": None, "settings": item}}
                          for item in trained],
        }), encoding="utf-8")
        receipt = directory / "provisional.json"
        receipt.write_text(json.dumps({
            "active_sha256": None, "target": settings["target"], "candidate": source, "qualified_builds": None,
            "candidate_index_sha256": index, "trained_builds": trained, "provisional": provisional,
            "training": {"recipe": native_pgo_training.RECIPE, "case_count": len(cases), "status": "passed",
                         "report": reference(root, training), "llvm_profdata": llvm_profdata},
        }), encoding="utf-8")
        return profile, receipt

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
            compiler = {"target": "x86_64-pc-windows-msvc", "compiler": {"release": "2.0.0"}}
            settings = {**compiler, "artifact": {"package": "machine_loop", "kind": "example"}}
            older_compiler = {**settings, "compiler": {"release": "1.0.0"}}
            different_flags = {**settings, "rustflags": ["-C", "opt-level=1"]}
            old = {"schema": 1, "profiles": [{"sha256": old_digest, "size": len(original), "format": "gzip",
                                                "qualified_builds": [settings, older_compiler, different_flags]}]}
            manifest.write_text(json.dumps(old), encoding="utf-8")
            self.assertEqual(native_pgo_training.qualified_builds(
                root, {**compiler, "profile_sha256": old_digest}, compiler), [settings])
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

            changed = b"{}\n"

            def change_manifest(root):
                manifest.write_bytes(changed)
                return source_index

            with patch("native_pgo_promote.passed_candidate", return_value=(report, [], ())), patch(
                "native_pgo_promote.snapshot", return_value=source,
            ), patch("native_pgo_promote.staged_identity", side_effect=change_manifest):
                with self.assertRaisesRegex(ValueError, "manifest changed during profile installation"):
                    install(root, report_path)
            self.assertEqual(manifest.read_bytes(), changed)
            self.assertFalse((store / f"{new_digest}.profdata.gz").exists())
            manifest.write_text(json.dumps(old), encoding="utf-8")

            with patch("native_pgo_promote.passed_candidate", return_value=(report, [], ())), patch(
                "native_pgo_promote.snapshot", return_value=source,
            ), patch("native_pgo_promote.staged_identity", return_value=source_index):
                receipt = install(root, report_path)
            retained, refreshed = json.loads(manifest.read_bytes())["profiles"]
            self.assertEqual(retained, {**old["profiles"][0], "qualified_builds": [older_compiler, different_flags]})
            self.assertEqual(refreshed["sha256"], new_digest)
            self.assertEqual(refreshed["qualified_builds"], [settings])
            self.assertEqual(gzip.decompress((root / receipt["payloads"][0]["path"]).read_bytes()), replacement)
            self.assertEqual(receipt, json.loads((group_path / "native-pgo-installation.json").read_bytes()))

"""Qualify a freshly trained Windows MSVC profile before it becomes active."""

from dataclasses import dataclass, replace
from functools import partial
from pathlib import Path
import tempfile

from commit_handoff import read_document, reference, snapshot
from component_performance import COMPONENTS, build_target
from fps.execution import GAME_FEATURE, build_game
from fps.floppy_fps.native.engine import build_example as build_floppy_fps
from fps.mixed_load_fps.native.engine import build_example as build_mixed_fps
from native_pgo_training import RECIPE, RECIPE_COUNTS, TRAINING_ROOT
from performance_batch import select_batch, staged_identity
from performance_evidence import publish_report
from tools.native_pgo import (
    PROFILE_STORE, SHA256, ProvisionalProfile, QualificationProfile, artifact_spec, extract_profile,
    read_profile_manifest, sha256,
)
from tools.native_release import NATIVE_BINARY, build_native


@dataclass(frozen=True)
class TrainingReceipt:
    record: dict
    identity: dict
    profile: ProvisionalProfile
    trained_settings: tuple
    compiler_settings: dict

    def validate_candidate(self, root):
        if (snapshot(root) != self.record["candidate"]
                or staged_identity(root) != self.record["candidate_index_sha256"]):
            raise ValueError("The working files or staged candidate changed since native PGO training.")


def benchmark_builds():
    return (
        (artifact_spec("machine_loop", "example", "mixed_load_fps", "release"), build_mixed_fps),
        (artifact_spec("machine_loop", "example", "floppy_fps", "release"), build_floppy_fps),
        (artifact_spec("gui", "bin", NATIVE_BINARY, "release", (GAME_FEATURE,)), build_game),
        *((artifact_spec(package, "bench", name, "bench"), partial(build_target, package, name))
          for (package, name), _ in COMPONENTS.values()),
    )


def release_artifacts():
    return tuple(artifact_spec("gui", "bin", NATIVE_BINARY, "release", features)
                 for features in ((), ("native-app-tests",)))


def read_training_receipt(root, path):
    if path.name != "provisional.json" or path.parent.parent != (root / TRAINING_ROOT).resolve():
        raise ValueError("Select the provisional.json from a standalone native PGO training run.")
    receipt, checksum = read_document(path)
    if receipt["active_sha256"] is not None or receipt["qualified_builds"] is not None:
        raise ValueError("Profile qualification requires standalone native PGO training.")
    training = receipt["training"]
    training_path = path.with_name("training.json")
    evidence, training_digest = read_document(training_path)
    expected_cases = [(case.id, case.backend) for backend in ("fps", "component")
                      for case in select_batch(backend=backend) if case.platform == "native"]
    training_reference = {"path": training_path.relative_to(root).as_posix(), "sha256": training_digest}
    if (training["report"] != training_reference
            or training["status"] != "passed" or training["recipe"] != RECIPE
            or training["case_count"] != len(expected_cases) or evidence["schema"] != 1
            or evidence["status"] != "passed" or evidence["recipe"] != RECIPE
            or evidence["active_sha256"] is not None or evidence["counts"] != RECIPE_COUNTS
            or training["llvm_profdata"] != evidence["llvm_profdata"]
            or any(receipt[key] != evidence[key] for key in
                   ("candidate", "candidate_index_sha256", "target", "provisional"))
            or [(row["case_id"], row["backend"]) for row in evidence["cases"]] != expected_cases):
        raise ValueError("The provisional profile has no matching complete native training record.")
    trained = tuple(receipt["trained_builds"])
    expected_artifacts = [spec for spec, _ in benchmark_builds()]
    if len(trained) != len(expected_artifacts):
        raise ValueError("The native PGO training record does not cover the current build inventory.")
    common = {key: value for key, value in trained[0].items() if key != "artifact"}
    recorded_artifacts = [row["pgo"] for row in evidence["artifacts"]]
    if (not all({**common, "artifact": spec} in trained for spec in expected_artifacts)
            or recorded_artifacts != [
                {"mode": "profile-generate", "profile_sha256": None, "settings": item} for item in trained
            ]
            or common["target"] != receipt["target"] or not receipt["target"].endswith("-windows-msvc")
            or common["compiler"] != evidence["compiler"]):
        raise ValueError("The native PGO training record does not cover the current build inventory.")
    provisional = receipt["provisional"]
    profile = path.with_name("emulator.profdata")
    if (provisional["path"] != profile.relative_to(root).as_posix()
            or not SHA256.fullmatch(provisional["sha256"])
            or type(provisional["size"]) is not int or provisional["size"] <= 0):
        raise ValueError("The native PGO training record has no valid isolated provisional profile.")
    result = TrainingReceipt(receipt, {"path": path.relative_to(root).as_posix(), "sha256": checksum},
                             ProvisionalProfile(profile, provisional["sha256"], provisional["size"]),
                             trained, common)
    result.validate_candidate(root)
    return result


def manifest_checksum(root):
    path = root / PROFILE_STORE / "manifest.json"
    return sha256(path) if path.exists() else None


def replacement_entries(root, manifest, verified_settings):
    entries = []
    assigned = []
    usable = []
    for entry in manifest["profiles"]:
        old_builds = entry["qualified_builds"]
        matching = [settings for settings in verified_settings if settings in old_builds]
        if not matching:
            entries.append(entry)
            continue
        remaining = [settings for settings in old_builds if settings not in verified_settings]
        if remaining:
            entries.append({**entry, "qualified_builds": remaining})
        assigned.extend(matching)
        try:
            extract_profile(root, entry)
        except ValueError:
            continue
        usable.extend(matching)
    if all(settings in usable and assigned.count(settings) == 1 for settings in verified_settings):
        raise ValueError("A compatible native PGO profile is already active for every verified build. "
                         "Use slowdown recovery for refreshes.")
    return entries


def verify_artifact(root, directory, settings, profile, executable, identity):
    if (not executable.is_relative_to(directory)
            or identity["sha256"] != sha256(executable)
            or identity["cargo_lock_sha256"] != sha256(root / "Cargo.lock")
            or identity["pgo"] != {"mode": "profile-use", "profile_sha256": profile.sha256,
                                   "settings": settings}):
        raise ValueError(f"{settings['artifact']['name']} did not prove use of the provisional native PGO profile.")
    return {"executable": reference(root, executable), **identity}


def release_identity(root, spec, selection, directory):
    directory.mkdir()
    receipt = directory / "artifact.json"
    executable = build_native(root, target=selection.target, features=spec["features"],
                              locked=True, record_destination=receipt, provisional_profiles=selection)
    evidence, _ = read_document(receipt)
    identity = {"sha256": evidence["artifact_sha256"], "cargo_lock_sha256": evidence["cargo_lock_sha256"],
                "pgo": {"mode": "profile-use", "profile_sha256": evidence["profile_sha256"],
                        "settings": evidence["settings"]}}
    return executable, identity


def qualify(root, path):
    training = read_training_receipt(root, path)
    compiler = training.compiler_settings
    release_settings = tuple({**compiler, "artifact": spec} for spec in release_artifacts())
    settings = (*training.trained_settings, *release_settings)
    base = manifest_checksum(root)
    replacement_entries(root, read_profile_manifest(root, allow_missing=True), settings)
    directory = Path(tempfile.mkdtemp(prefix="qualify-", dir=path.parent))
    selection = QualificationProfile(training.profile, settings, compiler["target"], directory / "target")
    builds = []
    for spec, build in benchmark_builds():
        executable, *_, identity = build(provisional_profiles=selection)
        builds.append(verify_artifact(root, directory, {**compiler, "artifact": spec}, training.profile,
                                      executable, identity))
    for number, spec in enumerate(release_artifacts()):
        output = directory / f"native-release-{number}"
        executable, identity = release_identity(root, spec, replace(selection, target_dir=output / "target"), output)
        builds.append(verify_artifact(root, output, {**compiler, "artifact": spec}, training.profile,
                                      executable, identity))
    training.validate_candidate(root)
    if manifest_checksum(root) != base:
        raise ValueError("The active native PGO manifest changed during profile qualification.")
    result = {
        "schema": 1, "status": "passed", "commit_verification": "pending", "training": training.identity,
        "manifest_base_sha256": base, "builds": builds,
    }
    report = path.with_name("qualification.json")
    publish_report(result, report)
    return report


def qualified_manifest(root, path):
    if path.name != "qualification.json" or path.parent.parent != (root / TRAINING_ROOT).resolve():
        raise ValueError("Select the qualification.json from a standalone native PGO training run.")
    qualification, checksum = read_document(path)
    training = read_training_receipt(root, path.with_name("provisional.json"))
    if (qualification["schema"] != 1 or qualification["status"] != "passed"
            or qualification["commit_verification"] != "pending" or qualification["training"] != training.identity
            or qualification["manifest_base_sha256"] != manifest_checksum(root)):
        raise ValueError("The qualification no longer matches the training receipt or active manifest.")
    specs = [spec for spec, _ in benchmark_builds()] + list(release_artifacts())
    settings = [{**training.compiler_settings, "artifact": spec} for spec in specs]
    build_records = qualification["builds"]
    if not isinstance(build_records, list) or len(build_records) != len(settings):
        raise ValueError("The qualification does not cover the current build inventory.")
    for expected, build in zip(settings, build_records, strict=True):
        executable = root / build["executable"]["path"]
        if (not executable.resolve().is_relative_to(path.parent)
                or build["executable"] != reference(root, executable)):
            raise ValueError("A qualified native executable is missing or changed.")
        verify_artifact(root, path.parent, expected, training.profile, executable, build)
    old = read_profile_manifest(root, allow_missing=True)
    entries = replacement_entries(root, old, settings)
    profile = training.profile
    retained = []
    other_profiles = []
    for existing in entries:
        if existing["sha256"] == profile.sha256:
            for build in existing["qualified_builds"]:
                if build not in retained:
                    retained.append(build)
        else:
            other_profiles.append(existing)
    entry = {
        "format": "gzip", "sha256": profile.sha256, "size": profile.size,
        "training": {"recipe": RECIPE, "case_count": sum(RECIPE_COUNTS.values()),
                     "revision": training.record["candidate"]["revision"],
                     "report_sha256": training.record["training"]["report"]["sha256"]},
        "qualification": {"revision": training.record["candidate"]["revision"], "report_sha256": checksum},
        "qualified_builds": [*retained, *settings],
    }
    return {**old, "profiles": [*other_profiles, entry]}, training, qualification["manifest_base_sha256"]

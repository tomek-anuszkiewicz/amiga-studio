"""Build the native application and record its release provenance."""

import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from tools.application_build_lock import application_build_lock
from tools.native_pgo import (
    BUILD_RECORDS, artifact_spec, cargo_artifact, cargo_diagnostics, cargo_messages, cargo_settings, native_environment,
    pgo_link_arguments, prepare_native_build, profile_matches, publish_build_record, sha256, source_identity,
)


NATIVE_BINARY = "amiga-studio"
FINAL_ROOT = BUILD_RECORDS / "final"
NATIVE_BUILDS = Path(".agent/tmp/application-builds/native")


def compile_application(root, target, locked, environment, settings, *, pgo_flag=None, diagnostics_path=None):
    spec = settings["artifact"]
    profile = spec["cargo_profile"]
    message_format = "json" if profile == "release" else "json-render-diagnostics"
    command = ["cargo", "build", "-p", "gui", "--bin", NATIVE_BINARY, "--profile", profile,
               f"--message-format={message_format}"]
    if target:
        command.extend(("--target", target))
    if spec["features"]:
        command.extend(("--features", ",".join(spec["features"])))
    if locked:
        command.append("--locked")
    if pgo_flag is not None:
        command.append("-vv")
    result = subprocess.run(command, cwd=root, env=environment, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE if pgo_flag is not None else None,
                            encoding="utf-8", errors="replace")
    if diagnostics_path is not None:
        diagnostics_path.write_text(cargo_diagnostics(result.stderr), encoding="utf-8")
    if profile == "release":
        for message in cargo_messages(result.stdout):
            if message.get("reason") == "compiler-message":
                diagnostic = message["message"]
                print((diagnostic.get("rendered") or diagnostic["message"]).rstrip(), file=sys.stderr)
    result.check_returncode()
    if pgo_flag is not None:
        pgo_link_arguments(result.stderr, NATIVE_BINARY, pgo_flag)
    artifact = cargo_artifact(result.stdout, settings, check_pgo=pgo_flag is not None)
    return (root / artifact["executable"]).resolve(), artifact.get("profile"), artifact.get("fresh")


def build_final(root, target):
    from tools.verify.native_pgo_training import train

    base = root / FINAL_ROOT
    base.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix="run-", dir=base))
    try:
        training, training_report = train(root, directory, target=target)
        profile_record = training_report["profile"]
        profile = root / profile_record["path"]
        if not profile_matches(profile, profile_record["size"], profile_record["sha256"]):
            raise ValueError("The merged profile changed before Native Final compilation.")
        if cargo_settings(root, target, training.environment_base) != training.settings:
            raise ValueError("Cargo selected different compiler, target, Rust flags or linker settings after training.")

        features = ("final",)
        target_dir = directory / "studio-target"
        pgo_flag = f"profile-use={profile}"
        environment = native_environment(
            {**training.environment_base, "CARGO_TARGET_DIR": str(target_dir),
             "CARGO_BUILD_BUILD_DIR": str(target_dir)}, training.settings, "release", "fat",
            pgo_flag=pgo_flag,
        )
        settings = {**training.settings, "lto": "fat",
                    "artifact": artifact_spec("gui", "bin", NATIVE_BINARY, "release", features)}
        executable, profile_settings, _ = compile_application(
            root, training.target, True, environment, settings, pgo_flag=pgo_flag,
            diagnostics_path=directory / "studio-build.log",
        )
        if not executable.is_relative_to(target_dir):
            raise ValueError("Cargo reported the Native Final executable outside its isolated target directory.")
        if (source_identity(root, environment) != training_report["source"]
                or sha256(root / "Cargo.lock") != training_report["cargo_lock_sha256"]):
            raise ValueError("The training source or Cargo.lock changed before Native Final finished.")
        if not profile_matches(profile, profile_record["size"], profile_record["sha256"]):
            raise ValueError("The merged profile changed during Native Final compilation.")

        receipt = {
            **training_report,
            "training_report_sha256": sha256(directory / "training.json"),
            "executable": executable.relative_to(root).as_posix(),
            "artifact_sha256": sha256(executable),
            "cargo_profile": profile_settings,
            "settings": settings,
            "pgo": {"mode": "profile-use", "profile_sha256": profile_record["sha256"],
                    "rustflags": [*settings["rustflags"], "-C", f"profile-use={profile_record['path']}"]},
        }
        path = directory / "native-final.json"
        publish_build_record(receipt, path)
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
        raise ValueError(f"Native Final build failed. See {directory.relative_to(root)}.\n{error}") from error
    print(f"Native Final build record: {path.relative_to(root)}", file=sys.stderr)
    return executable


def snapshot_executable(executable, directory, digest):
    """Keep the launched file separate from Cargo's mutable executable."""
    snapshot = directory / digest / executable.name
    snapshot.parent.mkdir(parents=True, exist_ok=True)
    # Different Cargo configurations can produce the same executable.
    with application_build_lock(snapshot.parent / "publish.lock"):
        if not snapshot.is_file() or sha256(snapshot) != digest:
            with tempfile.NamedTemporaryFile(dir=snapshot.parent, delete=False) as stream:
                temporary = Path(stream.name)
            try:
                shutil.copy2(executable, temporary)
                if sha256(temporary) != digest:
                    raise ValueError("The Native executable changed while publishing its snapshot.")
                temporary.replace(snapshot)
            finally:
                temporary.unlink(missing_ok=True)
        if sha256(snapshot) != digest:
            raise ValueError("The published Native executable does not match the build digest.")
    return snapshot


def dependency_digest(executable, root):
    """Hash the inputs named by Cargo's dependency file, including embedded files."""
    try:
        targets = executable.with_suffix(".d").read_text(encoding="utf-8").splitlines()
    except FileNotFoundError:
        return None
    _, separator, inputs = targets[0].partition(": ") if targets else ("", "", "")
    if not separator:
        return None
    digest = hashlib.sha256()
    for escaped in re.split(r"(?<!\\) ", inputs):
        name = escaped.replace(r"\ ", " ")
        path = root / name
        if not path.is_file():
            return None
        digest.update(name.encode() + b"\0" + sha256(path).encode())
    return digest.hexdigest()


def build_release_snapshot(root, build, directory, locked, environment):
    target_dir = directory / "cargo-target"
    latest = directory / "latest.json"
    try:
        previous = json.loads(latest.read_text(encoding="utf-8"))
    except (FileNotFoundError, UnicodeError, json.JSONDecodeError):
        previous = {}
    if not isinstance(previous, dict):
        previous = {}
    recovery = previous.get("recovery")
    if isinstance(recovery, str) and re.fullmatch(r"recovery-[a-zA-Z0-9_]+", recovery):
        environment = environment | {"CARGO_BUILD_BUILD_DIR": str(directory / recovery)}
    else:
        recovery = None

    def compile_snapshot():
        binary, profile, fresh = compile_application(root, build.target, locked, environment, build.settings)
        if not binary.is_relative_to(target_dir):
            raise ValueError("Cargo reported the Native executable outside its selected target directory.")
        return binary, build.artifact_identity(binary, profile), dependency_digest(binary, root), fresh

    executable, identity, inputs, fresh = compile_snapshot()
    # Compare the bytes of Cargo's reported inputs so restored modification
    # times cannot make a changed build appear valid.
    if fresh and (
        inputs is None or previous.get("dependencies_sha256") != inputs
        or previous.get("cargo_lock_sha256") != identity["cargo_lock_sha256"]
        or previous.get("sha256") != identity["sha256"]
    ):
        isolated = Path(tempfile.mkdtemp(prefix="recovery-", dir=directory))
        recovery = isolated.name
        environment = environment | {"CARGO_BUILD_BUILD_DIR": str(isolated)}
        executable, identity, inputs, fresh = compile_snapshot()
        if fresh:
            raise ValueError("Cargo did not rebuild the unverified Native executable.")
    snapshot = snapshot_executable(executable, root / NATIVE_BUILDS / "snapshots", identity["sha256"])
    publish_build_record({
        "dependencies_sha256": inputs,
        "cargo_lock_sha256": identity["cargo_lock_sha256"],
        "sha256": identity["sha256"],
        "recovery": recovery,
    }, latest)
    return snapshot, identity, fresh


def build_native(root, *, profile="release", target=None, features=(), locked=False, final=False):
    if final:
        if profile != "release" or features:
            raise ValueError("Native Final requires the release profile and selects its own Cargo features.")
        return build_final(root, target)

    environment = dict(os.environ)
    settings = {"artifact": artifact_spec("gui", "bin", NATIVE_BINARY, profile, features)}
    if profile != "release":
        executable, _, _ = compile_application(root, target, locked, environment, settings)
        return executable

    build = prepare_native_build(
        root, package="gui", kind="bin", name=NATIVE_BINARY, cargo_profile=profile,
        target=target, features=features, environment=environment,
    )
    overrides = {key: value for key, value in build.environment.items() if key.startswith("CARGO_PROFILE_RELEASE_")}
    configuration = {"settings": build.settings, "profile_environment": overrides}
    settings_digest = hashlib.sha256(json.dumps(configuration, sort_keys=True).encode()).hexdigest()
    directory = root / NATIVE_BUILDS / settings_digest
    target_dir = directory / "cargo-target"
    # Share Cargo's intermediate files while giving each configuration its own
    # top-level executable path. Cargo checks dependencies and build settings.
    cargo_directory = (environment.get("CARGO_TARGET_DIR") or environment.get("CARGO_BUILD_TARGET_DIR")
                       or str(root / "target"))
    build_environment = build.environment | {"CARGO_TARGET_DIR": str(target_dir)}
    build_environment.setdefault("CARGO_BUILD_BUILD_DIR", cargo_directory)
    directory.mkdir(parents=True, exist_ok=True)
    with application_build_lock(directory / "build.lock"):
        executable, identity, fresh = build_release_snapshot(root, build, directory, locked, build_environment)
    record = {
        "schema": 1,
        "executable": executable.relative_to(root).as_posix() if executable.is_relative_to(root) else str(executable),
        "source": build.source,
        **identity,
    }
    digest = hashlib.sha256(json.dumps(record, sort_keys=True).encode()).hexdigest()
    path = root / BUILD_RECORDS / "artifacts" / f"{digest}.json"
    publish_build_record(record, path)
    if fresh is not None:
        print(f"Native executable: {'fresh in Cargo' if fresh else 'compiled by Cargo'}", file=sys.stderr)
    print(f"Native build record: {path.relative_to(root)}", file=sys.stderr)
    return executable

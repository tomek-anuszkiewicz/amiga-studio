"""Build the native application and record its release provenance."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from tools.native_pgo import (
    BUILD_RECORDS, artifact_spec, cargo_artifact, cargo_diagnostics, cargo_messages, cargo_settings, native_environment,
    pgo_link_arguments, prepare_native_build, profile_matches, publish_build_record, sha256, source_identity,
)


NATIVE_BINARY = "amiga-studio"
FINAL_ROOT = BUILD_RECORDS / "final"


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
    return (root / artifact["executable"]).resolve(), artifact.get("profile")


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
        executable, profile_settings = compile_application(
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


def build_native(root, *, profile="release", target=None, features=(), locked=False, final=False):
    if final:
        if profile != "release" or features:
            raise ValueError("Native Final requires the release profile and selects its own Cargo features.")
        return build_final(root, target)

    environment = dict(os.environ)
    settings = {"artifact": artifact_spec("gui", "bin", NATIVE_BINARY, profile, features)}
    if profile != "release":
        executable, _ = compile_application(root, target, locked, environment, settings)
        return executable

    build = prepare_native_build(
        root, package="gui", kind="bin", name=NATIVE_BINARY, cargo_profile=profile,
        target=target, features=features, environment=environment,
    )
    executable, profile_settings = compile_application(root, build.target, locked, build.environment, build.settings)
    identity = build.artifact_identity(executable, profile_settings)
    record = {
        "schema": 1,
        "executable": executable.relative_to(root).as_posix() if executable.is_relative_to(root) else str(executable),
        "source": build.source,
        **identity,
    }
    digest = hashlib.sha256(json.dumps(record, sort_keys=True).encode()).hexdigest()
    path = root / BUILD_RECORDS / "artifacts" / f"{digest}.json"
    publish_build_record(record, path)
    print(f"Native build record: {path.relative_to(root)}", file=sys.stderr)
    return executable

"""Build the native application and record its release provenance."""

import os
import shutil
import subprocess
import sys

from tools.native_pgo import cargo_artifact, cargo_messages, prepare_native_pgo


NATIVE_BINARY = "amiga-studio"


def build_native(root, *, profile="release", target=None, features=(), locked=False,
                 record_destination=None, provisional_profiles=None, target_dir=None):
    command = ["cargo", "build", "-p", "gui", "--bin", NATIVE_BINARY, "--profile", profile]
    environment = None
    if target_dir is not None:
        output = str((root / target_dir).resolve())
        environment = dict(os.environ, CARGO_TARGET_DIR=output, CARGO_BUILD_BUILD_DIR=output)
    pgo = None
    if profile == "release":
        pgo = prepare_native_pgo(
            root, package="gui", kind="bin", name=NATIVE_BINARY, cargo_profile=profile,
            target=target, features=features,
            provisional_profiles=provisional_profiles, environment=environment,
        )
        target = pgo.target
        command.append("--message-format=json")
    else:
        command.append("--message-format=json-render-diagnostics")
    if target:
        command.extend(("--target", target))
    if features:
        command.extend(("--features", ",".join(features)))
    if locked:
        command.append("--locked")
    result = subprocess.run(
        command, cwd=root, env=pgo.environment if pgo else environment,
        stdout=subprocess.PIPE, encoding="utf-8", errors="replace",
    )

    if pgo:
        for message in cargo_messages(result.stdout):
            if message.get("reason") == "compiler-message":
                diagnostic = message["message"]
                print((diagnostic.get("rendered") or diagnostic["message"]).rstrip(), file=sys.stderr)
        result.check_returncode()
        artifact = cargo_artifact(result.stdout, pgo.settings)
        executable = (root / artifact["executable"]).resolve()
        record = pgo.record_artifact(executable)
        print(f"Native PGO build record: {record.relative_to(root)}", file=sys.stderr)
        if record_destination is not None:
            shutil.copyfile(record, record_destination)
        return executable

    result.check_returncode()
    artifacts = [
        message["executable"] for message in cargo_messages(result.stdout)
        if message.get("reason") == "compiler-artifact" and message.get("executable")
        and message["target"]["name"] == NATIVE_BINARY and "bin" in message["target"]["kind"]
    ]
    if len(artifacts) != 1:
        raise ValueError(f"Cargo did not report exactly one {NATIVE_BINARY} executable.")
    return (root / artifacts[0]).resolve()

"""Resolve native build settings and record the produced artifact."""

from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from tools.repository import git


BUILD_RECORDS = Path(".agent/tmp/native-build")
FLAG_SEPARATOR = "\x1f"
PGO_DIAGNOSTIC = re.compile(
    r"(?:could not|cannot|unable to|failed to) (?:load|open|read).*profile"
    r"|profile.*(?:malformed|invalid|unsupported)",
    re.IGNORECASE,
)

# Cargo supplies these values to its build scripts after resolving target
# configuration, environment overrides and compiler selection.
PROBE_MANIFEST = """\
[package]
name = "native-build-settings"
version = "0.0.0"
edition = "2021"
[workspace]
"""
PROBE_SCRIPT = """\
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    let rustc = env::var_os("RUSTC").unwrap();
    let compiler = Command::new(&rustc).arg("-vV").output().unwrap();
    assert!(compiler.status.success(), "rustc -vV failed");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let version = String::from_utf8(compiler.stdout).unwrap();
    let fields = ["release: ", "commit-hash: ", "LLVM version: "];
    let version = version
        .lines()
        .filter(|line| fields.iter().any(|field| line.starts_with(field)))
        .collect::<Vec<_>>()
        .join("\\n");
    fs::write(output.join("compiler"), version).unwrap();
    for key in ["TARGET", "CARGO_ENCODED_RUSTFLAGS", "RUSTC_LINKER"] {
        fs::write(output.join(key), env::var(key).unwrap_or_default()).unwrap();
    }
    if env::var("AMIGA_PGO_FIND_PROFDATA").as_deref() == Ok("1") {
        let sysroot = Command::new(&rustc)
            .args(["--print", "sysroot"])
            .output()
            .unwrap();
        assert!(sysroot.status.success(), "rustc --print sysroot failed");
        let sysroot = String::from_utf8(sysroot.stdout).unwrap();
        let profdata = PathBuf::from(sysroot.trim())
            .join("lib/rustlib")
            .join(env::var_os("HOST").unwrap())
            .join("bin")
            .join(format!("llvm-profdata{}", env::consts::EXE_SUFFIX));
        fs::write(output.join("profdata"), profdata.to_str().unwrap()).unwrap();
    }
}
"""


def cargo_messages(output):
    for line in output.splitlines():
        if line.startswith("{"):
            yield json.loads(line)


def cargo_artifact(output, settings, *, check_pgo=False):
    """Return one Cargo-reported executable with the expected features."""
    spec = settings["artifact"]
    artifacts = []
    for row in cargo_messages(output):
        if (check_pgo and row.get("reason") == "compiler-message"
                and PGO_DIAGNOSTIC.search(row["message"]["message"])):
            raise ValueError(f"Rustc reported a problem applying native PGO for {spec['name']}: "
                             f"{row['message']['message']}")
        if row.get("reason") == "compiler-artifact" and row.get("executable"):
            target = row["target"]
            if target["name"] == spec["name"] and spec["kind"] in target["kind"]:
                artifacts.append(row)
    if len(artifacts) != 1:
        raise ValueError(f"Cargo did not report exactly one {spec['name']} executable.")
    artifact = artifacts[0]
    profile = artifact.get("profile")
    if spec["cargo_profile"] in {"release", "bench"} and (
        not isinstance(profile, dict) or profile.get("opt_level") != "3"
    ):
        raise ValueError(f"Cargo did not report optimization level 3 for the {spec['name']} build.")
    if sorted(artifact["features"]) != spec["features"]:
        raise ValueError(f"Cargo reported unexpected features for the {spec['name']} build.")
    return artifact


def probe_cargo_settings(root, target, environment, *, find_profdata=False):
    cache = root / BUILD_RECORDS
    cache.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="cargo-settings-", dir=cache) as directory:
        probe = Path(directory)
        (probe / "Cargo.toml").write_text(PROBE_MANIFEST, encoding="utf-8")
        (probe / "build.rs").write_text(PROBE_SCRIPT, encoding="utf-8")
        (probe / "src").mkdir()
        (probe / "src/lib.rs").touch()

        command = [
            "cargo", "check", "--manifest-path", str(probe / "Cargo.toml"),
            "--target-dir", str(probe / "target"), "--offline", "--message-format=json",
        ]
        if target:
            command.extend(("--target", target))
        result = subprocess.run(
            command, cwd=root, env=environment | {
                "CARGO_BUILD_BUILD_DIR": str(probe / "target"),
                "AMIGA_PGO_FIND_PROFDATA": "1" if find_profdata else "0",
            },
            capture_output=True, encoding="utf-8", errors="replace",
        )
        if result.returncode:
            diagnostics = [
                row["message"].get("rendered") or row["message"]["message"]
                for row in cargo_messages(result.stdout) if row.get("reason") == "compiler-message"
            ]
            raise ValueError(f"Cannot resolve native Cargo settings: {result.stderr.strip()}\n"
                             + "\n".join(diagnostics))

        outputs = {
            message["out_dir"] for message in cargo_messages(result.stdout)
            if message.get("reason") == "build-script-executed"
        }
        if len(outputs) != 1:
            raise ValueError("Cargo must select exactly one native target for this build.")
        output = Path(outputs.pop())
        compiler = dict(
            line.split(": ", 1) for line in (output / "compiler").read_text(encoding="utf-8").splitlines()
            if ": " in line
        )
        required = ("release", "commit-hash", "LLVM version")
        if any(not compiler.get(key) for key in required):
            raise ValueError("The selected rustc did not report complete compiler and LLVM versions.")
        flags = (output / "CARGO_ENCODED_RUSTFLAGS").read_text(encoding="utf-8")
        linker = (output / "RUSTC_LINKER").read_text(encoding="utf-8")
        settings = {
            "target": (output / "TARGET").read_text(encoding="utf-8"),
            "compiler": {key: compiler[key] for key in required},
            "rustflags": flags.split(FLAG_SEPARATOR) if flags else [],
            "linker": Path(linker).name if linker else None,
        }
        profdata = Path((output / "profdata").read_text(encoding="utf-8")) if find_profdata else None
        return settings, profdata


def cargo_settings(root, target, environment):
    settings, _ = probe_cargo_settings(root, target, environment)
    return settings


def direct_pgo_environment(environment=None):
    # Match the direct compiler invocations used to train and qualify the
    # profile. A wrapped Windows build consumed the same profile but did not
    # reproduce the measured PGO speedup.
    return dict(os.environ if environment is None else environment) | {
        "RUSTC_WRAPPER": "",
        "RUSTC_WORKSPACE_WRAPPER": "",
        "CARGO_BUILD_RUSTC_WRAPPER": "",
        "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER": "",
    }


def cargo_training_settings(root, target, environment):
    settings, profdata = probe_cargo_settings(root, target, environment, find_profdata=True)
    if not profdata.is_file():
        raise ValueError("The selected rustc toolchain needs its llvm-tools component for native PGO training.")
    result = subprocess.run([profdata, "--version"], cwd=root, env=environment, capture_output=True,
                            text=True, encoding="utf-8", errors="replace")
    match = re.search(r"\bLLVM version ([0-9.]+)", result.stdout)
    version = settings["compiler"]["LLVM version"]
    if result.returncode or match is None or match[1] != version:
        raise ValueError(f"Native PGO training needs llvm-profdata from LLVM {version}.")
    return settings, profdata


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def source_identity(root, environment):
    """Fingerprint source apart from Cargo's output directories and resolved lockfile."""
    output_directories = [root / BUILD_RECORDS]
    for key in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"):
        if environment.get(key):
            directory = (root / environment[key]).resolve()
            if directory != root:
                output_directories.append(directory)
    try:
        revision = git(root, "rev-parse", "HEAD").decode().strip()
        changes = git(root, "diff", "--no-ext-diff", "--binary", "HEAD", "--", ".", ":(exclude)Cargo.lock")
        untracked = git(root, "ls-files", "--others", "--exclude-standard", "-z")
    except RuntimeError as error:
        raise ValueError(f"Cannot identify native build source: {error}") from error
    digest = hashlib.sha256(changes)
    for name in sorted(filter(None, untracked.split(b"\0"))):
        path = root / name.decode("utf-8")
        if path == root / "Cargo.lock" or any(path.is_relative_to(directory) for directory in output_directories):
            continue
        digest.update(name + b"\0")
        digest.update(sha256(path).encode())
    return {"revision": revision, "worktree_sha256": digest.hexdigest()}


def profile_matches(path, size, digest):
    try:
        return path.stat().st_size == size and sha256(path) == digest
    except FileNotFoundError:
        return False


def artifact_spec(package, kind, name, cargo_profile, features=()):
    return {
        "package": package, "kind": kind, "name": name, "cargo_profile": cargo_profile,
        "features": sorted(features),
    }


def pgo_link_arguments(diagnostics, name, pgo_flag):
    """Check only the artifact's rustc link arguments from Cargo's verbose diagnostics."""
    crate = name.replace("-", "_")
    invocations = [line for line in diagnostics.splitlines()
                   if line.lstrip().startswith("Running ") and f"--crate-name {crate} " in line
                   and re.search(r"--emit=[^ ]*\blink\b", line)]
    if len(invocations) != 1:
        raise ValueError(f"Cargo did not report one compiler link invocation for {name}.")
    link = invocations[0]
    if not re.search(r"(?:^|\s)-C lto(?:=(?:fat|true))?(?=\s|`|$)", link):
        raise ValueError(f"Cargo did not pass FatLTO to rustc for {name}.")
    if pgo_flag not in link:
        raise ValueError(f"Cargo did not pass the intended PGO path to rustc for {name}.")


def cargo_diagnostics(diagnostics):
    # Verbose Cargo traces can include commands with the child environment and
    # arbitrary build-script output. Keep Cargo's own status and errors.
    return "\n".join(line for line in diagnostics.splitlines()
                      if not line.lstrip().startswith(("Running ", "[", "process didn't exit successfully:")))


def native_environment(environment, settings, cargo_profile, lto, *, pgo_flag=None):
    """Set the profile LTO and PGO options for one Cargo child process."""
    flags = settings["rustflags"]
    codegen_options = {
        flag.removeprefix("-C").removeprefix("--codegen=").strip().split("=", 1)[0] for flag in flags
    }
    if codegen_options & {"lto", "linker-plugin-lto", "profile-use", "profile-generate"}:
        raise ValueError("Remove custom LTO and PGO Rust flags before using the Native build launcher.")
    if pgo_flag is not None:
        flags = [*flags, "-C", pgo_flag]
    return {
        **environment,
        f"CARGO_PROFILE_{cargo_profile.upper()}_LTO": lto,
        "CARGO_ENCODED_RUSTFLAGS": FLAG_SEPARATOR.join(flags),
    }


@dataclass(frozen=True)
class NativeBuild:
    root: Path
    settings: dict
    source: dict
    environment: dict

    @property
    def target(self):
        return self.settings["target"]

    def artifact_identity(self, executable, profile):
        """Return the inputs for an ordinary artifact and the digest of its executable."""
        if source_identity(self.root, self.environment) != self.source:
            raise ValueError("Native build inputs changed during Cargo execution. Build again before launching.")
        return {
            "sha256": sha256(executable),
            "cargo_lock_sha256": sha256(self.root / "Cargo.lock"),
            "profile": profile,
            "lto": self.settings["lto"],
            "pgo": {"mode": "off", "profile_sha256": None, "settings": self.settings},
        }


def prepare_native_build(root, *, package, kind, name, cargo_profile, features=(), target=None, environment=None):
    environment = dict(os.environ if environment is None else environment)
    settings = cargo_settings(root, target, environment)
    artifact = artifact_spec(package, kind, name, cargo_profile, features)
    environment = native_environment(environment, settings, cargo_profile, "off")
    settings.update(artifact=artifact, lto="off")
    return NativeBuild(root, settings, source_identity(root, environment), environment)


def publish_build_record(record, path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        try:
            json.dump(record, stream, sort_keys=True, indent=2)
            stream.write("\n")
            stream.close()
            temporary.replace(path)
        finally:
            stream.close()
            temporary.unlink(missing_ok=True)

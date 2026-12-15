"""Select a qualified native compiler profile and record the produced artifact."""

from dataclasses import dataclass
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import zlib

from tools.repository import git


PROFILE_STORE = Path("tools/native_profiles")
PGO_CACHE = Path(".agent/tmp/native-release-pgo")
FLAG_SEPARATOR = "\x1f"
SHA256 = re.compile(r"[0-9a-f]{64}")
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


def cargo_artifact(output, settings):
    """Return one Cargo-reported executable with the expected PGO settings."""
    spec = settings["artifact"]
    artifacts = []
    for row in cargo_messages(output):
        if row.get("reason") == "compiler-message" and PGO_DIAGNOSTIC.search(row["message"]["message"]):
            raise ValueError(f"Rustc reported a problem applying native PGO for {spec['name']}: "
                             f"{row['message']['message']}")
        if row.get("reason") == "compiler-artifact" and row.get("executable"):
            target = row["target"]
            if target["name"] == spec["name"] and spec["kind"] in target["kind"]:
                artifacts.append(row)
    if len(artifacts) != 1:
        raise ValueError(f"Cargo did not report exactly one {spec['name']} executable.")
    artifact = artifacts[0]
    if sorted(artifact["features"]) != spec["features"]:
        raise ValueError(f"Cargo reported unexpected features for the {spec['name']} PGO build.")
    return artifact


def probe_cargo_settings(root, target, environment, *, find_profdata=False):
    cache = root / PGO_CACHE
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
            raise ValueError("Cargo must select exactly one native target for this PGO build.")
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
    output_directories = [root / PGO_CACHE]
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


def cache_profile(root, digest, size, open_profile):
    if not isinstance(digest, str) or not SHA256.fullmatch(digest):
        raise ValueError("Invalid native PGO profile SHA-256.")
    if type(size) is not int or size <= 0:
        raise ValueError(f"Invalid native PGO profile size for {digest}.")
    directory = root / PGO_CACHE / "profiles" / digest
    directory.mkdir(parents=True, exist_ok=True)
    # Keep compiler fingerprints distinct from builds that used this profile
    # through a compiler wrapper before native PGO used direct compilation.
    destination = directory / "direct.profdata"
    with tempfile.NamedTemporaryFile(dir=directory, delete=False) as temporary:
        candidate = Path(temporary.name)
        try:
            actual_digest = hashlib.sha256()
            actual_size = 0
            with open_profile() as profile:
                for block in iter(lambda: profile.read(1024 * 1024), b""):
                    actual_size += len(block)
                    if actual_size > size:
                        raise ValueError(f"Native PGO profile size exceeds {size} bytes for {digest}.")
                    actual_digest.update(block)
                    temporary.write(block)
            if actual_size != size or actual_digest.hexdigest() != digest:
                raise ValueError(f"Native PGO profile size or SHA-256 does not match {digest}.")
            temporary.close()
            if not profile_matches(destination, size, digest):
                try:
                    candidate.replace(destination)
                except PermissionError:
                    # Windows can refuse replacement if a concurrent build has
                    # already installed and opened the same validated profile.
                    if not profile_matches(destination, size, digest):
                        raise
        except (OSError, EOFError, zlib.error) as error:
            raise ValueError(f"Cannot read or cache native PGO profile {digest}: {error}") from error
        finally:
            temporary.close()
            candidate.unlink(missing_ok=True)
    return destination


def extract_profile(root, profile):
    digest = profile.get("sha256")
    if profile.get("format") != "gzip":
        raise ValueError("Invalid native PGO profile format.")
    payload = root / PROFILE_STORE / f"{digest}.profdata.gz"
    return cache_profile(root, digest, profile.get("size"), lambda: gzip.open(payload, "rb"))


@dataclass(frozen=True)
class ProvisionalProfile:
    path: Path
    sha256: str
    size: int

    def cache(self, root):
        return cache_profile(root, self.sha256, self.size, lambda: self.path.open("rb"))


@dataclass(frozen=True)
class QualificationProfile:
    profile: ProvisionalProfile
    settings: tuple
    target: str
    target_dir: Path


@dataclass(frozen=True)
class NativePgoBuild:
    root: Path
    settings: dict
    profile_path: Path
    source: dict
    environment: dict

    @property
    def target(self):
        return self.settings["target"]

    def artifact_identity(self, executable):
        """Record the build and return the executable inputs reusable for timing."""
        receipt = json.loads(self.record_artifact(executable).read_bytes())
        return {
            "sha256": receipt["artifact_sha256"],
            "cargo_lock_sha256": receipt["cargo_lock_sha256"],
            "pgo": {"mode": "profile-use", "profile_sha256": receipt["profile_sha256"],
                    "settings": receipt["settings"]},
        }

    def record_artifact(self, executable):
        if source_identity(self.root, self.environment) != self.source:
            raise ValueError("Native build inputs changed during Cargo execution. Build again before launching.")
        # The launcher lets Cargo resolve and update its lockfile. Record the
        # exact result of that resolution after the successful build.
        lockfile = self.root / "Cargo.lock"
        artifact = {
            "schema": 1,
            "artifact_sha256": sha256(executable),
            "executable": executable.relative_to(self.root).as_posix()
            if executable.is_relative_to(self.root) else str(executable),
            "source": self.source,
            "cargo_lock_sha256": sha256(lockfile),
            "settings": self.settings,
            "profile_sha256": self.profile_path.parent.name,
        }
        data = (json.dumps(artifact, sort_keys=True, indent=2) + "\n").encode()
        directory = self.root / PGO_CACHE / "artifacts"
        directory.mkdir(parents=True, exist_ok=True)
        record = directory / f"{hashlib.sha256(data).hexdigest()}.json"
        with tempfile.NamedTemporaryFile(dir=directory, delete=False) as stream:
            temporary = Path(stream.name)
            try:
                stream.write(data)
                stream.close()
                temporary.replace(record)
            finally:
                stream.close()
                temporary.unlink(missing_ok=True)
        return record


def artifact_spec(package, kind, name, cargo_profile, features=()):
    return {
        "package": package, "kind": kind, "name": name, "cargo_profile": cargo_profile,
        "features": sorted(features),
    }


def read_profile_manifest(root, *, allow_missing=False):
    manifest_path = root / PROFILE_STORE / "manifest.json"
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        if allow_missing:
            return {"schema": 1, "profiles": []}
        raise
    if not isinstance(manifest, dict) or manifest.get("schema") != 1:
        raise ValueError(f"Unsupported native PGO manifest format in {PROFILE_STORE / 'manifest.json'}.")
    entries = manifest.get("profiles")
    if not isinstance(entries, list) or any(
        not isinstance(entry, dict) or not isinstance(entry.get("qualified_builds"), list)
        for entry in entries
    ):
        raise ValueError(f"Invalid native PGO profile entries in {PROFILE_STORE / 'manifest.json'}.")
    return manifest


def active_profile_path(root, settings, features, provisional_profiles):
    try:
        manifest = read_profile_manifest(root)
    except (OSError, ValueError) as error:
        raise ValueError(f"Cannot select native PGO profile for {settings['target']}: {error}") from error
    matches = [entry for entry in manifest["profiles"] if settings in entry["qualified_builds"]]
    if len(matches) != 1:
        compiler = settings["compiler"]
        artifact = settings["artifact"]
        raise ValueError(
            f"Expected one qualified native PGO profile for {settings['target']}, "
            f"rustc {compiler['release']} ({compiler['commit-hash']}), LLVM {compiler['LLVM version']}, "
            f"{artifact['package']}/{artifact['name']} "
            f"({artifact['cargo_profile']}, features: {', '.join(features) or 'none'}). "
            f"Check the compiler, linker and effective Rust flags against {PROFILE_STORE / 'manifest.json'}."
        )
    profile_path = extract_profile(root, matches[0])
    replacement = (provisional_profiles or {}).get(profile_path.parent.name)
    return replacement.cache(root) if replacement is not None else profile_path


def prepare_native_pgo(root, *, package, kind, name, cargo_profile, features=(), target=None,
                       environment=None, provisional_profiles=None):
    """Prepare a Cargo child environment for one qualified native build."""
    environment = direct_pgo_environment(environment)
    qualification = provisional_profiles if isinstance(provisional_profiles, QualificationProfile) else None
    if qualification is not None:
        if target is not None and target != qualification.target:
            raise ValueError("The qualification target differs from the requested native build target.")
        target = qualification.target
        output = str(qualification.target_dir)
        environment.update(CARGO_TARGET_DIR=output, CARGO_BUILD_BUILD_DIR=output)
    settings = cargo_settings(root, target, environment)
    settings["artifact"] = artifact_spec(package, kind, name, cargo_profile, features)
    source = source_identity(root, environment)
    try:
        if qualification is None:
            profile_path = active_profile_path(root, settings, features, provisional_profiles)
        else:
            if settings not in qualification.settings:
                raise ValueError("The native build settings differ from the selected profile qualification.")
            profile_path = qualification.profile.cache(root)
    except ValueError as error:
        raise ValueError(f"{settings['target']} native PGO build: {error}") from error
    environment["CARGO_ENCODED_RUSTFLAGS"] = FLAG_SEPARATOR.join(
        (*settings["rustflags"], "-C", f"profile-use={profile_path}")
    )
    return NativePgoBuild(root, settings, profile_path, source, environment)

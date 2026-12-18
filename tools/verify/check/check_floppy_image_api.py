"""Compile external consumers and check Rust diagnostics at marked expressions."""

from dataclasses import dataclass
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib


class ProbeFailure(RuntimeError):
    """A failure whose text is safe to include in a verification report."""


@dataclass(frozen=True)
class CargoSelection:
    target: str
    environment: dict[str, str]

    def run(self, directory, arguments, action):
        try:
            return subprocess.run(["cargo", *arguments], cwd=directory, env=self.environment,
                                  capture_output=True, encoding="utf-8", errors="replace", timeout=900)
        except (OSError, subprocess.TimeoutExpired):
            raise ProbeFailure(f"Could not complete Cargo {action}") from None

    def package_features(self, directory, package):
        result = self.run(directory, ["tree", "--locked", "--target", self.target, "-p", package,
                                      "--edges", "normal,build", "--prefix", "none",
                                      "--charset", "ascii", "--format", "{p}\t{f}"], "feature resolution")
        if result.returncode:
            raise ProbeFailure(f"Cargo feature resolution failed for {package} (exit {result.returncode})")
        features = set()
        for line in result.stdout.splitlines():
            if "\t" not in line:
                raise ProbeFailure(f"Unexpected Cargo feature record for {package}")
            identity, enabled = line.removesuffix(" (*)").split("\t", 1)
            # The lockfile comparison checks source identities. Cargo tree's displayed path is private.
            features.add((identity.partition(" (")[0], tuple(sorted(filter(None, enabled.strip().split(","))))))
        if not features:
            raise ProbeFailure(f"Cargo returned an empty feature graph for {package}")
        return features


def lock_entries(lockfile):
    entries = tomllib.loads(lockfile.read_text(encoding="utf-8"))["package"]
    return {(entry["name"], entry["version"], entry.get("source"), entry.get("checksum")) for entry in entries}


def marked_source(source):
    before, opening, rest = source.partition("[[")
    expression, closing, after = rest.partition("]]")
    if not opening or not closing or not expression or "\n" in expression or "[[" in after or "]]" in after:
        raise ProbeFailure("A denial requires one marked expression on a single source line")
    line = before.count("\n") + 1
    start = len(before.rsplit("\n", 1)[-1]) + 1
    return before + expression + after, (line, start, start + len(expression))


def check_result(label, result, source_file, denial=None):
    try:
        messages = [json.loads(line) for line in result.stdout.splitlines()]
        finished = [event["success"] for event in messages if event.get("reason") == "build-finished"]
        errors = [event for event in messages if event.get("reason") == "compiler-message"
                  and event["message"]["level"] == "error"]
        codes = [(entry["message"].get("code") or {}).get("code", "uncoded") for entry in errors]
    except (AttributeError, KeyError, TypeError, ValueError):
        raise ProbeFailure(f"{label}: Cargo returned invalid compiler diagnostics") from None
    if result.returncode == 0 and finished == [True] and not errors:
        if denial is None:
            return
        raise ProbeFailure(f"{label}: Forbidden expression compiled")
    if denial is None or result.returncode != 101 or finished != [False] or len(errors) != 1:
        detail = ", ".join(codes) or "none"
        raise ProbeFailure(f"{label}: Cargo failed (exit {result.returncode}, Rust error codes {detail})")
    code, (line, start, end) = denial
    diagnostic = errors[0]["message"]
    primary = [span for span in diagnostic.get("spans", []) if span.get("is_primary")]
    if codes != [code] or len(primary) != 1:
        raise ProbeFailure(f"{label}: Expected one {code} at the marked expression; found {', '.join(codes)}")
    span = primary[0]
    actual = (span["line_start"], span["line_end"], span["column_start"], span["column_end"])
    source_matches = (source_file.parent.parent / span["file_name"]).resolve() == source_file.resolve()
    if not source_matches or actual != (line, line, start, end):
        raise ProbeFailure(f"{label}: {code} did not identify the marked expression "
                           f"(line {actual[0]}, columns {actual[2]} to {actual[3]}; expected line {line}, columns {start} to {end})")


class Consumer:
    """Compile a downstream package under the chosen production build settings."""

    def __init__(self, selection, directory, dependency, dependency_path, target_directory, extra=()):
        self.selection = selection
        self.directory = directory
        self.dependency = dependency
        self.dependencies = {dependency: dependency_path, **dict(extra)}
        self.target_directory = target_directory
        self.source = directory / "src/lib.rs"
        self.source.parent.mkdir(parents=True)
        self.source.write_text("", encoding="utf-8")
        manifest = ('[package]\nname = "raw13_consumer"\nversion = "0.0.0"\nedition = "2021"\n[dependencies]\n')
        for name, path in self.dependencies.items():
            value = json.dumps(path.as_posix(), ensure_ascii=False)
            manifest += f'{name} = {{ path = {value} }}\n'
        (directory / "Cargo.toml").write_text(manifest, encoding="utf-8", newline="\n")

    def prepare(self, candidate):
        candidate_lock = candidate / "Cargo.lock"
        consumer_lock = self.directory / "Cargo.lock"
        shutil.copyfile(candidate_lock, consumer_lock)
        metadata = self.selection.run(self.directory, ["metadata", "--format-version", "1",
                                                      "--filter-platform", self.selection.target], "metadata")
        if metadata.returncode:
            raise ProbeFailure(f"Cargo metadata failed for {self.dependency} (exit {metadata.returncode})")
        try:
            document = json.loads(metadata.stdout)
            own = document["resolve"]["root"]
            manifest = next(package for package in document["packages"] if package["id"] == own)
            declared = {(item["name"], item["kind"]) for item in manifest["dependencies"]}
            if declared != {(dependency, None) for dependency in self.dependencies}:
                raise ProbeFailure(f"Unexpected consumer dependencies for {self.dependency}")
            added = lock_entries(consumer_lock) - lock_entries(candidate_lock) - {("raw13_consumer", "0.0.0", None, None)}
        except (KeyError, StopIteration, TypeError, ValueError):
            raise ProbeFailure(f"Invalid Cargo metadata or lockfile for {self.dependency}") from None
        if added:
            raise ProbeFailure(f"Consumer resolved packages absent from the candidate lockfile for {self.dependency}")
        expected = self.selection.package_features(candidate, self.dependency)
        actual = self.selection.package_features(self.directory, self.dependency)
        if expected != actual:
            raise ProbeFailure(f"Production package or feature selection differs for {self.dependency}")
        build_directory = candidate / ".agent/tmp/verification/floppy-image-api/cargo-intermediates"
        self.check_selection = CargoSelection(self.selection.target, {
            **self.selection.environment, "CARGO_BUILD_BUILD_DIR": str(build_directory),
        })

    def check(self, label, source, code=None):
        denial = None
        if code is not None:
            source, coordinates = marked_source(source)
            denial = (code, coordinates)
        self.source.write_text(source, encoding="utf-8", newline="\n")
        result = self.check_selection.run(self.directory, ["check", "--lib", "--release", "--locked",
                                          "--target", self.check_selection.target,
                                          "--target-dir", str(self.target_directory),
                                          "--message-format=json"], "check")
        check_result(label, result, self.source, denial)


def scratch_directory(candidate):
    if Path(tempfile.gettempdir()).resolve().is_relative_to(candidate.resolve()):
        raise ProbeFailure("Configure a system temporary directory outside the source checkout")
    return tempfile.TemporaryDirectory(prefix="amiga-floppy-api-")


def production_selection(web_environment, *, wasm):
    environment = {name: value for name, value in os.environ.items()
                   if name not in ("CARGO_BUILD_TARGET", "CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR",
                                   "CARGO_ENCODED_RUSTFLAGS", "AMIGA_WEB_PACKAGE")}
    if wasm:
        environment.update(web_environment)
        return CargoSelection("wasm32-unknown-unknown", environment)
    try:
        result = subprocess.run(["rustc", "-vV"], env=environment, capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired):
        raise ProbeFailure("Could not identify the native Rust target") from None
    hosts = [line.removeprefix("host: ") for line in result.stdout.splitlines() if line.startswith("host: ")]
    if result.returncode or len(hosts) != 1 or not hosts[0]:
        raise ProbeFailure("Could not identify the native Rust target")
    return CargoSelection(hosts[0], environment)


# Each marked access is compiled in a separate consumer source. Keep its positive
# counterpart on the same public route, so renaming an enclosing type cannot pass.
GUI_MEDIA = """
use exchange::commands::{CompletedTrack, FrontendEvent, HostCommand, HostReply, HostValue, ReadMedia};
use exchange::host_runtime::MediaEvent;
use exchange::machine_config::VideoStandard;
use exchange::media::{DiskSource, PreparedDisk, PreparedTrack};
use gui::runtime::AppHost;

fn prepared_from_source(bytes: Vec<u8>, video: VideoStandard) -> Result<PreparedDisk, String> {
    let _: DiskSource = gui::disk_storage::disk_image(bytes.clone(), None);
    gui::disk_storage::prepare_disk(&bytes, video, None)
}

fn command_disk(command: &HostCommand) -> Option<&PreparedDisk> {
    match command {
        HostCommand::Launch { setup, .. } => setup.disks.iter().flatten().next(),
        HostCommand::MountDisk { prepared, .. } => prepared.as_ref(),
        HostCommand::MediaPrepared(reply) => {
            let _: (u64, u64, usize, &str, VideoStandard) =
                (reply.request, reply.generation, reply.drive, &reply.disk_id, reply.video);
            reply.disk.as_ref()
        }
        _ => None,
    }
}

fn prepared_payload(disk: &PreparedDisk) {
    for track in &disk.tracks {
        match track {
            PreparedTrack::Empty => {}
            PreparedTrack::Sector { clock_hz, packed_bits } => {
                let _: (&u32, &[u8]) = (clock_hz, packed_bits);
            }
            PreparedTrack::Raw { bit_count, packed_bits } => {
                let _: (&u32, &[u8]) = (bit_count, packed_bits);
            }
        }
    }
}

fn restore_request(request: &ReadMedia) -> (u64, u64, usize, &str, VideoStandard) {
    (request.request, request.generation, request.drive, &request.disk_id, request.video)
}

fn recording(event: &MediaEvent) -> Option<&CompletedTrack> {
    match event {
        MediaEvent::Read(request) => { let _ = restore_request(request); None }
        MediaEvent::Recording(track) => Some(track),
        _ => None,
    }
}

fn event_payload(event: &FrontendEvent) {
    if let FrontendEvent::ReadMedia(request) = event {
        let _ = restore_request(request);
    }
    if let FrontendEvent::CompletedTrack(track) = event {
        recording_payload(track);
    }
}

fn recording_payload(track: &CompletedTrack) {
    let _: (u64, u64, usize, &str, usize) =
        (track.mount_id(), track.sequence(), track.drive(), track.disk_id(), track.surface());
    let _: (u32, u32, u32, &[u8], &[u32]) =
        (track.clock_hz(), track.turn_cck(), track.bit_count(), track.packed_bits(),
         track.exceptional_positions());
}

fn drive_reply(host: &AppHost, reply: &HostReply) {
    let _: bool = host.status.drives[0].inserted;
    if let Ok(HostValue::Drive { inserted, tracks_match }) = &reply.value {
        let _: (u64, &bool, &Option<bool>) = (reply.id, inserted, tracks_match);
    }
}
"""
GUI_DENIALS = (
    ("direct emulator import", "E0432", "use [[machine_loop]];"),
    ("GUI emulator re-export", "E0432", "use [[gui::machine_loop]];"),
    ("Exchange emulator re-export", "E0432", "use [[exchange::machine_loop]];"),
    ("Exchange mounted disk re-export", "E0432", "use [[exchange::media::FloppyDisk]];"),
    ("GUI host emulator field", "E0609", "fn deny(host: &AppHost) { let _ = &host.[[machine]]; }"),
    ("drive status mounted disk field", "E0609",
     "fn deny(reply: &HostReply) { let _ = &reply.status.drives[0].[[disk]]; }"),
    ("prepared command disk method", "E0599",
     "fn deny(command: &HostCommand) { let _ = command_disk(command).cloned().unwrap().[[into_tracks]](); }"),
    ("completed recording snapshot", "E0609",
     "fn deny(event: &MediaEvent) { let _ = &recording(event).unwrap().[[snapshot]]; }"),
)

EMULATOR_MEDIA = """
use machine_loop::{floppy::FloppyDisk, A500Machine};

fn emulator_media(_: &A500Machine, disk: FloppyDisk) -> usize {
    disk.into_tracks().len()
}
"""
EMULATOR_DENIALS = (
    ("direct GUI import", "E0432", "use [[gui]];"),
    ("direct codec import", "E0432", "use [[floppy_image]];"),
    ("emulator GUI re-export", "E0432", "use [[machine_loop::gui]];"),
    ("emulator codec re-export", "E0432", "use [[machine_loop::floppy_image]];"),
)


def run_surface(candidate, directory, selection, package, positive, denials, extra=()):
    crates = candidate / "crates"
    consumer = Consumer(selection, directory / package, package, crates / package,
                        directory / "target", extra=((name, crates / name) for name in extra))
    consumer.prepare(candidate)
    positive = "#![allow(dead_code, unused_imports)]\n" + positive
    consumer.check(f"{package} positive consumer", positive)
    for label, code, probe in denials:
        consumer.check(f"{package} {label}", positive + "\n" + probe + "\n", code)


def main():
    candidate = Path(__file__).resolve().parents[3]
    sys.path.insert(0, str(candidate / "tools"))
    from web import WEB_ENVIRONMENT

    try:
        with scratch_directory(candidate) as temporary:
            for name in ("native", "wasm"):
                selection = production_selection(WEB_ENVIRONMENT, wasm=name == "wasm")
                directory = Path(temporary) / name
                for package, positive, denials, extra in (
                    ("gui", GUI_MEDIA, GUI_DENIALS, ("exchange",)),
                    ("machine_loop", EMULATOR_MEDIA, EMULATOR_DENIALS, ()),
                ):
                    print(f"[CHECK] {name} {package} media API", flush=True)
                    run_surface(candidate, directory, selection, package, positive, denials, extra)
                    print(f"[PASS] {name} {package} media API", flush=True)
    except ProbeFailure as error:
        print(f"[FAIL] {error}", file=sys.stderr)
        return 1
    except (OSError, ValueError):
        print("[FAIL] Could not prepare the downstream media API check", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

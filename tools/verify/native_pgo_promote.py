"""Qualify or install a provisional native PGO profile."""

import argparse
from contextlib import ExitStack, contextmanager
from errno import EACCES, EAGAIN, EWOULDBLOCK
import gzip
from hashlib import sha256 as digest_bytes
import json
import os
from pathlib import Path
from shutil import copyfile
import subprocess
import sys
import tempfile

sys.path[:0] = [str(Path(__file__).resolve().parents[2]), str(Path(__file__).resolve().parents[2] / "tests")]
from commit_handoff import ordinary_outputs, read_document, read_success, reference, snapshot
from native_pgo_qualification import manifest_checksum, qualified_manifest, qualify
from native_pgo_training import matching_build_settings
from performance_batch import REFRESH_DIRECTORY, RESULTS_FOLDER, native_profile, select_batch, staged_identity
from performance_evidence import publish_report
from tools.native_pgo import PGO_CACHE, PROFILE_STORE, ProvisionalProfile, sha256
from tools.repository import REPO_ROOT


def passed_candidate(root, path):
    report, _ = read_document(path)
    refresh = report.get("pgo_refresh")
    cases = select_batch()
    selection = [case.selection() for case in cases]
    first = (report.get("first_pass") or {}).get("cases", [])
    final = report.get("cases", [])
    if (path.name != "performance.json" or path.parent.parent.name != RESULTS_FOLDER
            or report.get("mode") != "acceptance" or report.get("status") != "passed"
            or report.get("pending") != [] or (refresh or {}).get("status") != "passed"
            or refresh.get("release_qualification") != "passed"
            or report.get("selection") != selection
            or [row.get("id") for row in first] != [case.id for case in cases]
            or [row.get("id") for row in final if row.get("status") == "passed"] != [case.id for case in cases]):
        raise ValueError("An accepted full commit run with a successful native PGO refresh is required.")
    parent = path.parents[2]
    ordinary = report["ordinary"]
    ordinary_record, _ = read_document(root / ordinary["path"])
    checked, receipt = read_success(root, parent, ordinary_record["selection"], ordinary_record["no_coverage"])
    if receipt != ordinary or checked["source"] != report["source"]:
        raise ValueError("The refreshed profile has no matching passed ordinary commit verification.")
    outputs = (*ordinary_outputs(parent), parent / RESULTS_FOLDER)
    if snapshot(root, outputs) != report["source"] or staged_identity(root) != report["candidate_index_sha256"]:
        raise ValueError("The working files or staged candidate changed since the PGO refresh passed.")
    return report, cases, outputs


def release_record(root, refresh, entry, settings):
    builds = [item for item in refresh.get("native_release_builds", [])
              if item["settings"] == settings and item["profile_sha256"] == entry.sha256]
    if len(builds) != 1:
        raise ValueError("A qualified native release build is missing for the refreshed profile.")
    build = builds[0]
    record_path = root / build["record"]["path"]
    record, digest = read_document(record_path)
    executable = root / build["executable"]["path"]
    if (digest != build["record"]["sha256"] or record["settings"] != settings
            or record["profile_sha256"] != entry.sha256
            or sha256(executable) != build["executable"]["sha256"]
            or record["artifact_sha256"] != build["executable"]["sha256"]):
        raise ValueError("The native release build evidence no longer matches the refreshed profile.")
    return build["record"]


def refreshed_manifest(root, report, cases, old):
    refresh = report["pgo_refresh"]
    groups = refresh["profiles"]
    selected = {group["active_sha256"]: group for group in groups}
    if not groups or len(selected) != len(groups):
        raise ValueError("The refresh has no unique set of previous profile digests.")
    previous = {entry["sha256"]: entry for entry in old["profiles"]}
    if not selected.keys() <= previous.keys():
        raise ValueError("A refreshed profile is no longer active in the manifest.")
    resolved = {}
    updated = []
    for active, profile in previous.items():
        if active not in selected:
            updated.append(profile)
            continue
        group = selected[active]
        data = group["provisional"]
        candidate = ProvisionalProfile((root / data["path"]).resolve(), data["sha256"], data["size"])
        qualified = group["qualified_builds"]
        common = {key: value for key, value in qualified[0].items() if key != "artifact"} if qualified else {}
        if (group["candidate"] != report["source"] or candidate.sha256 == active
                or not candidate.path.is_relative_to(root / REFRESH_DIRECTORY)
                or not qualified or qualified != matching_build_settings(profile["qualified_builds"], common)):
            raise ValueError("The provisional profile does not match the verified native build group.")
        training = group["training"]
        evidence, digest = read_document(root / training["report"]["path"])
        if (training["status"] != "passed" or training["recipe"] != "full-native-62"
                or training["case_count"] != 62 or digest != training["report"]["sha256"]
                or evidence["status"] != "passed" or evidence["provisional"] != data):
            raise ValueError("The refreshed profile has no complete native training record.")
        build_records = [release_record(root, refresh, candidate, settings)
                         for settings in qualified
                         if settings["artifact"]["package"] == "gui" and settings["artifact"]["kind"] == "bin"
                         and "fps-benchmark" not in settings["artifact"]["features"]]
        compiled = candidate.cache(root)
        resolved[active] = (candidate, compiled)
        remaining = [settings for settings in profile["qualified_builds"] if settings not in qualified]
        if remaining:
            updated.append({**profile, "qualified_builds": remaining})
        updated.append({
            **profile, "sha256": candidate.sha256, "size": candidate.size,
            "qualified_builds": qualified,
            "training": {"recipe": training["recipe"], "case_count": training["case_count"],
                         "revision": report["source"]["revision"], "report_sha256": digest},
            "qualification": {"revision": report["source"]["revision"],
                              "native_release_record_sha256": [record["sha256"] for record in build_records]},
        })

    for case, before, after in zip(cases, report["first_pass"]["cases"], report["cases"], strict=True):
        earlier = native_profile(case, before.get("result"))
        current = native_profile(case, after.get("result"))
        if earlier is not None and earlier["profile_sha256"] in resolved:
            active = earlier["profile_sha256"]
            expected, _ = resolved[active]
            if (earlier["settings"] not in selected[active]["qualified_builds"] or current is None
                    or current["profile_sha256"] != expected.sha256 or current["settings"] != earlier["settings"]):
                raise ValueError(f"{case.id} did not pass with the selected provisional profile.")
    return {**old, "profiles": updated}, resolved


def install(root, report_path):
    report, cases, outputs = passed_candidate(root, report_path)
    store = root / PROFILE_STORE
    manifest_path = store / "manifest.json"
    old, base = read_document(manifest_path)
    updated, replacements = refreshed_manifest(root, report, cases, old)
    profiles = {candidate.sha256: compiled for candidate, compiled in replacements.values()}

    def validate_candidate():
        if snapshot(root, outputs) != report["source"] or staged_identity(root) != report["candidate_index_sha256"]:
            raise ValueError("The working files or staged candidate changed during profile installation.")

    return install_profiles(root, updated, profiles, base, validate_candidate,
                            report_path.with_name("native-pgo-installation.json"),
                            {"performance": reference(root, report_path)})


def activate(root, report_path):
    updated, training, base = qualified_manifest(root, report_path)
    profile = training.profile

    def validate_candidate():
        training.validate_candidate(root)

    return install_profiles(root, updated, {profile.sha256: profile.cache(root)}, base, validate_candidate,
                            report_path.with_name("native-pgo-installation.json"),
                            {"qualification": reference(root, report_path), "commit_verification": "pending"})


@contextmanager
def installation_lock(path):
    with path.open("a+b") as lock:
        try:
            if os.name == "nt":
                import msvcrt

                lock.seek(0)
                msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl

                fcntl.flock(lock.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            if error.errno in (EACCES, EAGAIN, EWOULDBLOCK):
                raise ValueError("Another native PGO installation is in progress.") from error
            raise
        yield


def install_profiles(root, manifest, profiles, base, validate_candidate, receipt_path, receipt):
    store = root / PROFILE_STORE
    manifest_path = store / "manifest.json"
    cache = root / PGO_CACHE
    cache.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="profile-promotion-", dir=cache) as pending:
        pending = Path(pending)
        staged_manifest = pending / "manifest.json"
        staged_manifest.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        for digest, compiled in profiles.items():
            contents = compiled.read_bytes()
            if digest_bytes(contents).hexdigest() != digest:
                raise ValueError("The verified native PGO profile changed before installation.")
            compressed = gzip.compress(contents, compresslevel=6, mtime=0)
            (pending / f"{digest}.profdata.gz").write_bytes(compressed)
        with installation_lock(cache / "installation.lock"), ExitStack() as rollback:
            validate_candidate()
            if manifest_checksum(root) != base:
                raise ValueError("The active native PGO manifest changed during profile installation.")
            store.mkdir(parents=True, exist_ok=True)
            payloads = []
            for digest in profiles:
                payload = store / f"{digest}.profdata.gz"
                if payload.exists():
                    if digest_bytes(gzip.decompress(payload.read_bytes())).hexdigest() != digest:
                        raise ValueError("An existing native PGO profile payload has the wrong digest.")
                else:
                    (pending / payload.name).replace(payload)
                    rollback.callback(payload.unlink, missing_ok=True)
                payloads.append(reference(root, payload))
            manifest_reference = {**reference(root, staged_manifest), "path": manifest_path.relative_to(root).as_posix()}
            receipt = {**receipt, "manifest": manifest_reference, "payloads": payloads}
            previous_receipt = pending / "previous-receipt.json"
            if receipt_path.exists():
                copyfile(receipt_path, previous_receipt)
            publish_report(receipt, receipt_path)
            if previous_receipt.exists():
                rollback.callback(previous_receipt.replace, receipt_path)
            else:
                rollback.callback(receipt_path.unlink, missing_ok=True)
            # A launcher can select the new profile once its files and receipt are in place.
            staged_manifest.replace(manifest_path)
            rollback.pop_all()
    return receipt


def main(arguments):
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--qualify", action="store_true", help="Build and qualify a standalone provisional profile")
    mode.add_argument("--activate", action="store_true", help="Install an explicitly approved standalone qualification")
    parser.add_argument("report", type=Path, help="Provisional receipt, qualification report or full performance report")
    args = parser.parse_args(arguments)
    report = args.report.resolve()
    try:
        if args.qualify:
            result = {"qualification": reference(REPO_ROOT, qualify(REPO_ROOT, report)),
                      "commit_verification": "pending"}
        else:
            result = activate(REPO_ROOT, report) if args.activate else install(REPO_ROOT, report)
    except KeyboardInterrupt:
        print("[INTERRUPTED] Native PGO profile maintenance.", file=sys.stderr)
        return 130
    except (OSError, RuntimeError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print(f"[FAILED] {error}", file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

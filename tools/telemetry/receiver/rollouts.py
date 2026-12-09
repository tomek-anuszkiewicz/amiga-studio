"""Resolve mounted native rollouts and attribute their turns to a registration."""

from collections import OrderedDict
from dataclasses import dataclass, replace
import json
import os
from pathlib import Path

from common.registration import CaptureError, epoch_ns, path_identity, read_json, thread_id, write_json
from common.rollouts import (
    Rollout, identifier, json_lines, linked, otlp_turn_coverage, rollout_turns, safe_file, snapshot, utc,
)


ROLLOUT_HEADER_LIMIT = 512 * 1024


def rollout_paths(codex_home: Path, thread: str) -> set[Path]:
    return {
        path
        for source in ("sessions", "archived_sessions")
        for path in (codex_home / source).rglob(f"rollout-*-{thread}.jsonl")
        if path.is_file()
    }


def rollout_header(stream, thread: str, common: str, *, resolve_common) -> dict:
    line = stream.readline(ROLLOUT_HEADER_LIMIT)
    if not line.endswith(b"\n"):
        raise CaptureError("The selected rollout header is incomplete.")
    header = json.loads(line)
    info = header["payload"]
    if header["type"] != "session_meta" or info["id"] != thread:
        raise CaptureError("The rollout header does not match the selected thread.")
    actual = resolve_common(info["cwd"])
    if actual != common:
        raise CaptureError("The selected rollout belongs to a different Git repository.")
    return info


def rollout_files(codex_home):
    for directory in (codex_home / "sessions", codex_home / "archived_sessions"):
        if linked(directory):
            continue
        for current, subdirs, names in os.walk(directory):
            root = Path(current)
            subdirs[:] = [name for name in subdirs if not linked(root / name)]
            for name in names:
                if name.startswith("rollout-") and name.endswith(".jsonl"):
                    yield root / name


def source_stamp(path):
    stat = path.stat()
    return stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns, stat.st_ino


@dataclass(eq=False)
class RolloutSource:
    rollout: Rollout
    header_size: int
    stamp: tuple[int, int, int, int]


def source_from_header(path, first, header_size, stamp):
    payload = first["payload"]
    if first["type"] != "session_meta":
        return None
    thread = identifier(payload["id"])
    if not path.name.endswith(f"-{thread}.jsonl"):
        return None
    source = payload.get("source")
    parent = None
    if isinstance(source, dict):
        subagent = source.get("subagent")
        if isinstance(subagent, dict):
            spawn = subagent.get("thread_spawn")
            if isinstance(spawn, dict):
                parent = identifier(spawn["parent_thread_id"])
    cwd = payload.get("cwd")
    rollout = Rollout(path, thread, parent, utc(first["timestamp"]), Path(cwd) if cwd else None, first)
    return RolloutSource(rollout, header_size, stamp)


def read_rollout_header(path, stamp):
    safe_file(path)
    with path.open("rb") as stream:
        line = stream.readline()
    if not line.endswith(b"\n"):
        return None
    return source_from_header(path, json.loads(line), len(line), stamp)


def unique_rollout(candidates, read):
    if len(candidates) == 1:
        return candidates[0]
    if candidates:
        original, _ = read(candidates[0])
        if all(read(candidate)[0] == original for candidate in candidates[1:]):
            return candidates[0]
    return None


def select_rollout(rollout, bounds, repository, *, ancestors=(), covered_roots=frozenset(),
                   inherited_turns=(), resolve_common, read):
    data, changing = read(rollout)
    rows, error = json_lines(data)
    if not rows or rows[0].value != rollout.header:
        rollout.gap = "The rollout header changed while collecting"
        return
    rollout.lines = rows
    rollout.turns = rollout_turns(rows)
    start, end = utc(bounds["start_utc"]), utc(bounds["end_utc"])
    start_turn, end_turn = bounds.get("start_turn_id"), bounds.get("end_turn_id")
    after_turn = bounds.get("after_turn_id")
    gaps = []
    if changing:
        gaps.append("Source changed during the bounded read")
    if error:
        gaps.append(error)
    for marker in (start_turn, end_turn, after_turn):
        if marker and marker not in rollout.turns:
            gaps.append(f"Boundary turn not found: {marker}")
    if all(marker is None or marker in rollout.turns for marker in (start_turn, end_turn, after_turn)):
        inherited = set(inherited_turns).union(*(item.turns.keys() for item in ancestors))
        first_number = rollout.turns[start_turn]["start"].number if start_turn else 0
        if after_turn:
            first_number = max(first_number, rollout.turns[after_turn]["start"].number + 1)
        last_start = rollout.turns[end_turn]["start"].number if end_turn else len(rows)
        selected = []
        admitted_turns = set()
        for turn_id, turn in rollout.turns.items():
            if not first_number <= turn["start"].number <= last_start:
                continue
            if turn_id in inherited or (ancestors and turn["root"] not in covered_roots):
                continue
            if turn["thread_ids"] - {rollout.thread}:
                continue
            try:
                selected_rows = [
                    row for row in turn["rows"] if start <= utc(row.value.get("timestamp")) <= end
                ]
            except ValueError:
                gaps.append(f"Unusable timestamp in turn {turn_id}")
                continue
            if not selected_rows:
                continue
            if any(resolve_common(cwd) != repository for cwd in turn["cwd"]):
                gaps.append(f"Git identity could not be verified for turn {turn_id}")
                continue
            admitted_turns.add(turn_id)
            selected.extend(selected_rows)
            if turn["end"] is None or turn["end"] not in selected_rows:
                gaps.append(f"Terminal event unavailable inside the selected range for {turn_id}")
        # A fresh child may contain an inherited parent prefix with rewritten timestamps.
        # Keep its own header, never the inherited prefix. A dedicated root can preserve
        # session-level rows when its entire timeline and every turn belong to this run.
        if selected and start <= rollout.created <= end:
            if rollout.parent is None and admitted_turns == set(rollout.turns) and all(
                row.value.get("type") != "session_meta" for row in rows[1:]
            ):
                try:
                    all_in_range = all(start <= utc(row.value.get("timestamp")) <= end for row in rows)
                except ValueError:
                    all_in_range = False
                if all_in_range:
                    selected = rows
            else:
                selected.insert(0, rows[0])
        rollout.selected = selected
        rollout.covered_turns = admitted_turns
    if not rollout.selected:
        gaps.append("No attributable records in the selected range")
    rollout.gap = "; ".join(gaps) or None


def selected_rollouts(registration, repository, headers, *, resolve_common, read):
    admitted = {}
    boundary = {}
    gaps = {}
    for thread_bounds in registration["threads"]:
        thread = identifier(thread_bounds["id"])
        if thread == registration["root_thread_id"] and registration.get("after_turn_id"):
            thread_bounds = {**thread_bounds, "after_turn_id": registration["after_turn_id"]}
        boundary[thread] = thread_bounds
        item = unique_rollout(headers.get(thread, []), read)
        if item is None:
            gaps[thread] = "Rollout missing or conflicting copies share the same identity"
        elif item.cwd is None or resolve_common(item.cwd) != repository:
            gaps[thread] = "Rollout checkout does not verify against the registered Git identity"
        elif item.parent is not None:
            # An explicitly resumed child still must exclude its copied parent history.
            parent = unique_rollout(headers.get(item.parent, []), read)
            if parent is None:
                gaps[thread] = "Parent history is unavailable to separate the resumed child's own turns"
                continue
            parent_rows, _ = json_lines(read(parent)[0])
            parent_turns = rollout_turns(parent_rows)
            select_rollout(item, thread_bounds, repository, inherited_turns=parent_turns,
                           resolve_common=resolve_common, read=read)
            admitted[thread] = (item, ())
        else:
            select_rollout(item, thread_bounds, repository, resolve_common=resolve_common, read=read)
            admitted[thread] = (item, ())
    while True:
        newly_admitted = {}
        for thread, candidates in headers.items():
            if thread in boundary:
                continue
            verified = [candidate for candidate in candidates if candidate.parent in admitted]
            if not verified:
                continue
            roots = []
            for candidate in verified:
                parent, ancestors = admitted[candidate.parent]
                root = ancestors[-1] if ancestors else parent
                if not parent.covered_turns:
                    continue
                bounds = boundary[root.thread]
                if utc(bounds["start_utc"]) <= candidate.created <= utc(bounds["end_utc"]):
                    roots.append((candidate, bounds, (parent, *ancestors), root.covered_turns))
            if not roots:
                continue
            item = unique_rollout(candidates, read)
            if item is None:
                gaps[thread] = "Conflicting descendant rollouts share the same identity"
                continue
            candidate, bounds, ancestors, covered = next(
                (entry for entry in roots if entry[0].path == item.path), roots[0]
            )
            if candidate.cwd is None or resolve_common(candidate.cwd) != repository:
                gaps[thread] = "Descendant checkout does not verify against the registered Git identity"
                continue
            child_bounds = {"start_utc": candidate.created.isoformat(), "end_utc": bounds["end_utc"]}
            # An intermediate parent also has to have a covered turn carrying this root turn.
            parent = ancestors[0]
            if parent is not ancestors[-1]:
                covered = covered & {parent.turns[key]["root"] for key in parent.covered_turns}
            select_rollout(candidate, child_bounds, repository, ancestors=ancestors, covered_roots=covered,
                           resolve_common=resolve_common, read=read)
            if candidate.covered_turns:
                newly_admitted[thread] = (candidate, ancestors)
                boundary[thread] = child_bounds
            else:
                gaps[thread] = candidate.gap
        if not newly_admitted:
            break
        admitted.update(newly_admitted)
    lineage = {key: item for key, (item, _) in admitted.items()}
    gaps.update({key: item.gap for key, item in lineage.items() if item.gap})
    return lineage, boundary, gaps


class RolloutLineage:
    def __init__(self, project, codex_home: Path, source_id=None):
        self.project = project
        self.codex_home = codex_home.resolve()
        self.source_id = source_id or path_identity(self.codex_home)
        self.path = project.plain_path(project.control / f"lineage-{self.source_id}.json")
        self.verified = read_json(self.path) if self.path.exists() else {}
        self.by_thread = {}
        self.by_path = {}
        self.unusable = {}
        self.coverage = OrderedDict()

    def request(self):
        return RolloutRequest(self)

    def remember(self, source):
        rollout = source.rollout
        self.by_thread.setdefault(rollout.thread, {})[rollout.path] = source
        self.by_path[rollout.path] = source

    def forget(self, source):
        rollout = source.rollout
        del self.by_path[rollout.path]
        paths = self.by_thread[rollout.thread]
        del paths[rollout.path]
        if not paths:
            del self.by_thread[rollout.thread]


class RolloutChanged(Exception):
    """A discovered rollout disappeared or no longer has the indexed header."""


class RolloutRequest:
    """Share one directory sweep and any reads needed to validate changes."""

    def __init__(self, lineage):
        self.lineage = lineage
        self.scanned = False

    def scan(self):
        if self.scanned:
            return
        self.scanned = True
        unusable = {}
        for path in rollout_files(self.lineage.codex_home):
            if path in self.lineage.by_path:
                continue
            try:
                stamp = source_stamp(path)
            except OSError:
                continue
            try:
                source = None if self.lineage.unusable.get(path) == stamp else read_rollout_header(path, stamp)
            except OSError:
                continue
            except (KeyError, TypeError, ValueError, OverflowError):
                source = None
            if source is None:
                unusable[path] = stamp
            else:
                self.lineage.remember(source)
        self.lineage.unusable = unusable

    def read(self, source, stamp):
        path = source.rollout.path
        try:
            data, changing = snapshot(path)
            end = data.find(b"\n")
            changing = changing or stamp != source_stamp(path)
        except OSError:
            pass
        else:
            try:
                first = json.loads(data[:end]) if end >= 0 else None
            except ValueError:
                first = None
            if first == source.rollout.header:
                if not changing:
                    source.stamp = stamp
                return data, changing
            if not changing:
                self.replace_header(source, first, end + 1, stamp)
                self.scan()
                raise RolloutChanged()
        self.lineage.forget(source)
        self.scan()
        raise RolloutChanged()

    def replace_header(self, source, first, header_size, stamp):
        path = source.rollout.path
        self.lineage.forget(source)
        try:
            replacement = source_from_header(path, first, header_size, stamp)
        except (KeyError, TypeError, ValueError, OverflowError):
            replacement = None
        if replacement is None:
            self.lineage.unusable[path] = stamp
        else:
            self.lineage.remember(replacement)

    def current(self, thread):
        sources = list(self.lineage.by_thread.get(thread, {}).values())
        current = {}
        for source in sources:
            try:
                current[source] = source_stamp(source.rollout.path)
            except OSError:
                self.lineage.forget(source)
        return current, len(current) == len(sources)

    def candidates(self, thread):
        sources, intact = self.current(thread)
        if not self.scanned and (not sources or not intact):
            self.scan()
            sources, _ = self.current(thread)
        return sources

    def parent(self, child: str, resolve_common) -> tuple[str, int] | None:
        candidates = self.candidates(child)
        if len(candidates) > 1:
            # A sweep can discover an archive copy while the cached path now holds another session.
            for source, stamp in candidates.items():
                if source.stamp != stamp:
                    try:
                        self.read(source, stamp)
                    except RolloutChanged:
                        pass  # The read already refreshed the cache.
            candidates = self.candidates(child)
        if not candidates:
            previous = self.lineage.verified.get(child)
            return tuple(previous) if previous is not None else None
        if len(candidates) != 1:
            return None
        source = next(iter(candidates))
        if source.header_size > ROLLOUT_HEADER_LIMIT:
            return None
        rollout = source.rollout
        if rollout.parent is None or rollout.cwd is None or resolve_common(rollout.cwd) != self.lineage.project.common:
            return None
        try:
            parent = thread_id(rollout.parent)
            return parent, epoch_ns(rollout.header["payload"]["timestamp"])
        except (KeyError, TypeError, ValueError):
            return None

    def native_turns(self, root, bounds, threads, resolve_common):
        scanned = self.scanned
        sources = self.sources(threads)
        if self.scanned != scanned:
            # A miss can also discover another copy of a previously looked-up rollout.
            sources = self.sources(threads)
        if not sources:
            return {}
        coverage = self.lineage.coverage
        versions = tuple(sorted(sources.items(), key=lambda entry: entry[0].rollout.path))
        key = (root, tuple(sorted(bounds.items())), versions, resolve_common)
        if key in coverage:
            coverage.move_to_end(key)
            return coverage[key]

        headers = {}
        snapshots = {}

        def read(rollout):
            source = self.lineage.by_path[rollout.path]
            if source not in snapshots:
                snapshots[source] = self.read(source, sources[source])
            return snapshots[source]

        for source, stamp in versions:
            rollout = replace(source.rollout)
            headers.setdefault(rollout.thread, []).append(rollout)
            # A header used to match a descendant can change even when no native
            # turns in its file overlap this selection.
            if source.stamp != stamp:
                read(rollout)
        registration = {"root_thread_id": root, "threads": [bounds]}
        selected_rollouts(registration, self.lineage.project.common, headers, resolve_common=resolve_common, read=read)
        # A checked descendant can have only excluded turns and be absent from the
        # selected lineage. Its known intervals still apply before forwarding.
        result = {
            thread: otlp_turn_coverage(rollout, bounds["end_utc"])
            for thread, candidates in headers.items()
            for rollout in candidates if rollout.turns
        }
        if not any(changing for _, changing in snapshots.values()):
            coverage[key] = result
            if len(coverage) > 32:
                coverage.popitem(last=False)
        return result

    def sources(self, threads):
        sources = {}
        for thread in sorted(threads):
            sources.update(self.candidates(thread))
        return sources

    def save(self, proved: dict[str, tuple[str, int]]):
        # Persist only ancestry used to accept telemetry for a selected run.
        verified = self.lineage.verified
        confirmed = {
            child: list(evidence) for child, evidence in proved.items() if list(evidence) != verified.get(child)
        }
        if confirmed:
            updated = {**verified, **confirmed}
            self.lineage.project.require_ignored(self.lineage.path)
            write_json(self.lineage.path, updated)
            self.lineage.verified = updated

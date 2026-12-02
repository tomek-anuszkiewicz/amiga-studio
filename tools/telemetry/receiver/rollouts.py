"""Resolve mounted native rollouts and attribute their turns to a registration."""

from functools import lru_cache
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


def rollout_headers(codex_home, *, paths=None):
    found = {}
    for path in rollout_files(codex_home) if paths is None else paths:
        name = path.name
        try:
            safe_file(path)
            with path.open("rb") as stream:
                first = json.loads(stream.readline())
            payload = first["payload"]
            if first["type"] != "session_meta":
                continue
            thread = identifier(payload["id"])
            if not name.endswith(f"-{thread}.jsonl"):
                continue
            source = payload.get("source")
            parent = None
            if isinstance(source, dict):
                subagent = source.get("subagent")
                if isinstance(subagent, dict):
                    spawn = subagent.get("thread_spawn")
                    if isinstance(spawn, dict):
                        parent = identifier(spawn["parent_thread_id"])
            cwd = payload.get("cwd")
            rollout = Rollout(path, thread, parent, utc(first["timestamp"]),
                              Path(cwd) if cwd else None, first)
        except (OSError, KeyError, TypeError, ValueError):
            continue
        found.setdefault(thread, []).append(rollout)
    return found


def unique_rollout(candidates):
    if len(candidates) == 1:
        return candidates[0]
    if candidates:
        original = candidates[0].path.read_bytes()
        if all(candidate.path.read_bytes() == original for candidate in candidates[1:]):
            return candidates[0]
    return None


def select_rollout(rollout, bounds, repository, *, ancestors=(), covered_roots=frozenset(),
                   inherited_turns=(), resolve_common):
    data, changing = snapshot(rollout.path)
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


def selected_rollouts(codex_home, registration, repository, *, headers=None, resolve_common):
    if headers is None:
        headers = rollout_headers(codex_home)
    admitted = {}
    boundary = {}
    gaps = {}
    for thread_bounds in registration["threads"]:
        thread = identifier(thread_bounds["id"])
        if thread == registration["root_thread_id"] and registration.get("after_turn_id"):
            thread_bounds = {**thread_bounds, "after_turn_id": registration["after_turn_id"]}
        boundary[thread] = thread_bounds
        item = unique_rollout(headers.get(thread, []))
        if item is None:
            gaps[thread] = "Rollout missing or conflicting copies share the same identity"
        elif item.cwd is None or resolve_common(item.cwd) != repository:
            gaps[thread] = "Rollout checkout does not verify against the registered Git identity"
        elif item.parent is not None:
            # An explicitly resumed child still must exclude its copied parent history.
            parent = unique_rollout(headers.get(item.parent, []))
            if parent is None:
                gaps[thread] = "Parent history is unavailable to separate the resumed child's own turns"
                continue
            parent_rows, _ = json_lines(parent.path.read_bytes())
            parent_turns = rollout_turns(parent_rows)
            select_rollout(item, thread_bounds, repository, inherited_turns=parent_turns,
                           resolve_common=resolve_common)
            admitted[thread] = (item, ())
        else:
            select_rollout(item, thread_bounds, repository, resolve_common=resolve_common)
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
            item = unique_rollout(candidates)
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
                           resolve_common=resolve_common)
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


@lru_cache(maxsize=32)
def native_turns(common, codex_home, root, bounds, sources, resolve_common):
    # Cache covered IDs and excluded intervals rather than retaining native records.
    headers = rollout_headers(codex_home, paths=[path for path, *_ in sources])
    selection = dict(bounds)
    registration = {"root_thread_id": root, "threads": [selection]}
    selected_rollouts(codex_home, registration, common, headers=headers, resolve_common=resolve_common)
    # A checked descendant can have only excluded turns and be absent from the
    # selected lineage. Its known intervals still apply before forwarding.
    return {
        thread: otlp_turn_coverage(rollout, selection["end_utc"])
        for thread, candidates in headers.items()
        for rollout in candidates if rollout.turns
    }


class RolloutLineage:
    def __init__(self, project, codex_home: Path, source_id=None):
        self.project = project
        self.codex_home = codex_home.resolve()
        self.source_id = source_id or path_identity(self.codex_home)
        self.path = project.plain_path(project.control / f"lineage-{self.source_id}.json")
        self.verified = read_json(self.path) if self.path.exists() else {}
        self.unsaved = set()

    def parent(self, child: str, resolve_common) -> tuple[str, int] | None:
        if child in self.verified:
            return tuple(self.verified[child])
        candidates = rollout_paths(self.codex_home, child)
        if len(candidates) != 1:
            return None
        try:
            with candidates.pop().open("rb") as stream:
                info = rollout_header(stream, child, self.project.common, resolve_common=resolve_common)
            parent = thread_id(info["source"]["subagent"]["thread_spawn"]["parent_thread_id"])
            evidence = (parent, epoch_ns(info["timestamp"]))
        except (KeyError, OSError, TypeError, ValueError):
            return None
        self.verified[child] = evidence
        self.unsaved.add(child)
        return evidence

    def save(self, proved: set[str]):
        # The persistent cache contains only descendants of a selected thread.
        if proved & self.unsaved:
            durable = {key: value for key, value in self.verified.items() if key not in self.unsaved}
            durable.update({child: self.verified[child] for child in proved})
            self.project.require_ignored(self.path)
            write_json(self.path, durable)
            self.unsaved.difference_update(proved)

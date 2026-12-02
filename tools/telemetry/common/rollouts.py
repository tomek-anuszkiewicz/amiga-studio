"""Parse native rollout and JSONL data shared by the host and Receiver."""

from dataclasses import dataclass, field
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import time


TERMINAL_EVENTS = {"task_complete", "turn_aborted", "turn_failed"}
SAFE_ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]*\Z")


def identifier(value):
    if not isinstance(value, str) or not SAFE_ID.fullmatch(value) or value.endswith("."):
        raise ValueError(f"Invalid identifier: {value!r}")
    return value


def utc(value):
    if not isinstance(value, str):
        raise ValueError("Expected an offset-aware timestamp")
    stamp = datetime.fromisoformat(value)
    if stamp.tzinfo is None:
        raise ValueError("Expected an offset-aware timestamp")
    return stamp.astimezone(timezone.utc)


def ns(stamp):
    delta = stamp - datetime(1970, 1, 1, tzinfo=timezone.utc)
    return (delta.days * 86400 + delta.seconds) * 10**9 + delta.microseconds * 1000


def linked(path):
    return path.is_symlink() or getattr(path, "is_junction", lambda: False)()


def safe_file(path, *, single_link=False):
    if any(linked(parent) for parent in (path, *path.parents)) or not path.is_file():
        raise ValueError(f"Expected a regular file without links: {path}")
    if single_link and path.stat().st_nlink != 1:
        raise ValueError(f"Hard-linked input is outside the selected file boundary: {path}")
    return path


def snapshot(path):
    def state():
        stat = path.stat()
        return (stat.st_size, stat.st_mtime_ns, stat.st_ino)

    before = state()
    data = path.read_bytes()
    time.sleep(0.05)
    return data, before != state() or len(data) != before[0]


@dataclass
class Line:
    number: int
    start: int
    end: int
    raw: bytes
    value: dict


def json_lines(data):
    """Return the well-formed newline-terminated prefix and describe an invalid tail."""
    rows = []
    offset = 0
    for number, part in enumerate(data.split(b"\n")[:-1], 1):
        raw = part + b"\n"
        try:
            value = json.loads(raw)
            if not isinstance(value, dict):
                raise ValueError("Expected an object")
        except (ValueError, UnicodeError):
            return rows, f"Invalid JSONL at line {number}, byte {offset}"
        rows.append(Line(number, offset, offset + len(raw), raw, value))
        offset += len(raw)
    return rows, f"Unterminated JSONL at byte {offset}" if offset < len(data) else None


@dataclass
class Rollout:
    path: Path
    thread: str
    parent: str | None
    created: datetime
    cwd: Path | None
    header: dict
    lines: list[Line] = field(default_factory=list)
    selected: list[Line] = field(default_factory=list)
    turns: dict = field(default_factory=dict)
    covered_turns: set = field(default_factory=set)
    gap: str | None = None


def rollout_turns(rows):
    turns = {}
    active = None
    for row in rows:
        item = row.value
        payload = item.get("payload")
        if not isinstance(payload, dict):
            active = None
            continue
        kind = item.get("type")
        event = payload.get("type")
        thread_turn = payload.get("turn_id")
        if kind == "session_meta":
            active = None
            continue
        if kind == "event_msg" and event == "task_started" and isinstance(thread_turn, str):
            active = thread_turn
            turns[active] = {
                "start": row, "end": None, "rows": [], "root": payload.get("root_turn_id"),
                "cwd": [], "thread_ids": set(),
            }
        if active is None or (thread_turn is not None and thread_turn != active):
            continue
        turn = turns[active]
        turn["rows"].append(row)
        if kind == "turn_context" and isinstance(payload.get("cwd"), str):
            turn["cwd"].append(Path(payload["cwd"]))
        if isinstance(payload.get("thread_id"), str):
            turn["thread_ids"].add(payload["thread_id"])
        if kind == "event_msg" and event in TERMINAL_EVENTS:
            turn["end"] = row
            active = None
    return turns


@dataclass(frozen=True)
class OtlpTurnCoverage:
    covered: frozenset[str] = frozenset()
    excluded: tuple[tuple[int, int], ...] = ()

    def includes(self, turn, start, end):
        if turn is not None:
            return turn in self.covered
        return not any(first <= end and start <= last for first, last in self.excluded)


def otlp_turn_coverage(rollout, end_utc):
    excluded = []
    for key, other in rollout.turns.items():
        if key in rollout.covered_turns:
            continue
        first = ns(utc(other["start"].value["timestamp"]))
        last = ns(utc(other["end"].value["timestamp"] if other["end"] else end_utc))
        excluded.append((first, last))
    return OtlpTurnCoverage(frozenset(rollout.covered_turns), tuple(excluded))

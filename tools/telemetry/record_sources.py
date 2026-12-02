"""Correlate selected host archive records without rewriting their sources."""

from common.otlp import SIGNALS, attributed_records, items, record_interval, within_bounds
from common.registration import CaptureError
from common.rollouts import SAFE_ID, TERMINAL_EVENTS, otlp_turn_coverage, rollout_turns
from registry import git_path

OTLP_SIGNALS = {resource: (scope, leaf) for resource, scope, leaf in SIGNALS.values()}


def common_dir(cwd):
    try:
        return git_path(cwd, "--git-common-dir")
    except (CaptureError, OSError):
        return None


def archived_turns(rows, first_range, thread):
    turns = rollout_turns(rows)
    if rows[0].value.get("type") == "session_meta" or any(
        turn["start"] is rows[0] for turn in turns.values()
    ):
        return turns, True
    if first_range["start"] <= 0 or first_range["first_line"] <= 1:
        return turns, False

    # Only a contiguous leading fragment can lack its opening event. The
    # retained native terminal event supplies the ID independently of the manifest.
    prefix = []
    ids = set()
    count = first_range["last_line"] - first_range["first_line"] + 1
    if not 0 < count <= len(rows) or rows[count - 1].end != first_range["end"] - first_range["start"]:
        return turns, False
    for row in rows[:count]:
        kind = row.value.get("type")
        payload = row.value.get("payload")
        if kind == "session_meta" or not isinstance(payload, dict):
            break
        if payload.get("thread_id", thread) != thread:
            break
        event = payload.get("type") if kind == "event_msg" else None
        if event == "task_started":
            break
        turn_id = payload.get("turn_id")
        if turn_id is not None:
            if not isinstance(turn_id, str) or not SAFE_ID.fullmatch(turn_id):
                break
            ids.add(turn_id)
        prefix.append(row)
        if event in TERMINAL_EVENTS:
            if turn_id is None or ids != {turn_id} or turn_id in turns:
                break
            turns[turn_id] = {"start": None, "end": row, "rows": prefix, "root": None,
                              "cwd": [], "thread_ids": set()}
            return turns, True
    return turns, False


def response_text(payload):
    if isinstance(payload.get("content"), list):
        return "".join(
            part.get("text", "") for part in payload["content"]
            if isinstance(part, dict) and isinstance(part.get("text"), str)
        )
    return ""


def cli_turn(rows, lineage, requested, *, allow_incomplete=False):
    if not rows or rows[0].value.get("type") != "thread.started":
        raise ValueError("CLI stream has no leading thread.started")
    thread = rows[0].value.get("thread_id")
    rollout = lineage.get(thread)
    if rollout is None:
        raise ValueError("CLI stream thread is outside the verified execution")
    starts = [row.value for row in rows if row.value.get("type") == "turn.started"]
    terminals = [row.value for row in rows if row.value.get("type") in {"turn.completed", "turn.failed"}]
    if (sum(row.value.get("type") == "thread.started" for row in rows) != 1
            or len(starts) != 1 or len(terminals) > 1
            or (terminals and rows[-1].value != terminals[0])
            or (not terminals and not allow_incomplete)):
        raise ValueError("CLI stream cannot be joined as a single admitted turn")
    messages = [
        row.value["item"]["text"] for row in rows
        if row.value.get("type") == "item.completed" and isinstance(row.value.get("item"), dict)
        and row.value["item"].get("type") == "agent_message"
        and isinstance(row.value["item"].get("text"), str)
    ]
    ids = {item["turn_id"] for item in starts + terminals if item.get("turn_id")}
    if len(ids) > 1:
        raise ValueError("CLI stream reports conflicting turn IDs")
    matches = []
    for turn_id, turn in rollout.turns.items():
        native = [
            response_text(row.value["payload"]) for row in turn["rows"]
            if row.value.get("type") == "response_item"
            and row.value["payload"].get("type") == "message"
            and row.value["payload"].get("role") == "assistant"
            and row.value["payload"].get("phase") in {"commentary", "final_answer"}
        ]
        if not terminals:
            native = native[:len(messages)]
        if (turn["end"] or not terminals) and (turn_id in ids or (not ids and messages and messages == native)):
            matches.append(turn_id)
    if len(matches) != 1 or matches[0] not in rollout.covered_turns:
        raise ValueError("CLI output does not uniquely match an admitted native turn")
    turn_id = matches[0]
    if requested is not None and requested != turn_id:
        raise ValueError("CLI turn differs from the selected turn ID")
    turn = rollout.turns[turn_id]
    if turn["start"] is None or any(row not in rollout.selected for row in turn["rows"]):
        raise ValueError("CLI stream includes a turn that is only partly inside the selected boundary")
    return thread, turn_id, bool(terminals)


def otlp_envelope(value):
    if len(value) != 1 or next(iter(value)) not in OTLP_SIGNALS:
        raise ValueError("Only OTLP log and span envelopes are supported")
    signal = next(iter(value))
    resources = items(value, signal)
    if not resources:
        raise ValueError("Empty OTLP resource envelope")
    return signal, resources


def otlp_items(value):
    signal, resources = otlp_envelope(value)
    scope_key, leaf = OTLP_SIGNALS[signal]
    for resource in resources:
        for group in items(resource, scope_key):
            for item, attrs in attributed_records(leaf, resource, group):
                yield leaf, item, attrs


def otlp_record_in_range(leaf, item, attrs, lineage, bounds, coverage):
    thread = attrs["conversation.id"]
    rollout = lineage.get(thread)
    if rollout is None or not rollout.covered_turns:
        return False
    start, end = record_interval(leaf, item, attrs)
    if not within_bounds(bounds[thread], start, end):
        return False
    if thread not in coverage:
        coverage[thread] = otlp_turn_coverage(rollout, bounds[thread]["end_utc"])
    return coverage[thread].includes(attrs.get("turn.id"), start, end)


def otlp_selection(value, lineage, bounds, *, route=None):
    # Validate every record. Only mixed envelopes are encoded again.
    signal, resources = otlp_envelope(value)
    scope_key, leaf = OTLP_SIGNALS[signal]
    kept_resources = []
    dropped = 0
    coverage = {}
    for resource in resources:
        kept_groups = []
        for group in items(resource, scope_key):
            kept_items = []
            for item, attrs in attributed_records(leaf, resource, group, expected_route=route):
                try:
                    if attrs is not None and otlp_record_in_range(leaf, item, attrs, lineage, bounds, coverage):
                        kept_items.append(item)
                        continue
                except (KeyError, TypeError, ValueError, OverflowError):
                    pass
                dropped += 1
            if kept_items:
                kept_groups.append({**group, leaf: kept_items})
        if kept_groups:
            kept_resources.append({**resource, scope_key: kept_groups})
    if not kept_resources:
        return None, dropped
    if not dropped:
        return value, 0
    return {signal: kept_resources}, dropped

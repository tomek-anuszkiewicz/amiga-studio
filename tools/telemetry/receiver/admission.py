"""Admit OTLP records using verified rollout ancestry and execution time bounds."""

from collections import Counter

from common.otlp import DIAGNOSTIC_KEY, ROUTE_KEY, SIGNALS, attributed_records, items, record_interval, within_bounds
from common.registration import epoch_ns, write_json
from common.rollouts import OtlpTurnCoverage
from receiver.project import RegistrationIndex
from receiver.rollouts import RolloutChanged, RolloutLineage


MAX_PARENT_DEPTH = 32
OPEN_END = "9999-12-31T23:59:59Z"
NO_TURN_COVERAGE = OtlpTurnCoverage()


def with_route(resource: dict, route: str, diagnostic: bool) -> dict:
    attributes = [item for item in items(resource, "attributes") if item.get("key") not in (ROUTE_KEY, DIAGNOSTIC_KEY)]
    attributes.append({"key": ROUTE_KEY, "value": {"stringValue": route}})
    if diagnostic:
        attributes.append({"key": DIAGNOSTIC_KEY, "value": {"boolValue": True}})
    return {**resource, "attributes": attributes}


class Admission:
    def __init__(self, project, lineage: RolloutLineage):
        self.project = project
        self.lineage = lineage
        self.registrations = RegistrationIndex(project)
        self.stats = Counter()

    def filter(self, endpoint: str, message: dict, *, resolve_common, diagnostic=False) -> dict:
        resource_key, scope_key, leaf = SIGNALS[endpoint]
        selections = self.registrations.selections
        rollouts = self.lineage.request()

        parents = {}
        turns = {}
        proved = {}
        watermarks = {}
        counters = Counter()
        output = []
        for group in items(message, resource_key):
            routes = {}
            for scope in items(group, scope_key):
                records = {}
                for record, attrs in attributed_records(leaf, group, scope, ignore_route=True):
                    if attrs is None:
                        counters["unattributed_or_invalid"] += 1
                        continue
                    try:
                        start, end = record_interval(leaf, record, attrs)
                    except (ValueError, OverflowError):
                        counters["unattributed_or_invalid"] += 1
                        continue
                    match, descendants = self.match_record(
                        attrs, start, end, selections, rollouts, parents, turns, counters, resolve_common,
                    )
                    if match is None:
                        continue
                    path, registration, selection = match
                    proved.update({child: parents[child] for child in descendants})
                    if selection["end_utc"] is not None:
                        counters["accepted_after_stop"] += 1
                    counters["accepted"] += 1
                    route = f"{registration['task_id']}/{registration['execution_id']}"
                    records.setdefault(route, []).append(record)
                    watermarks[path] = (registration, max(end, watermarks.get(path, (None, 0))[1]))
                for route, accepted in records.items():
                    routes.setdefault(route, []).append({**scope, leaf: accepted})
            for route, scopes in routes.items():
                self.project.require_ignored(self.project.archive / route / "otel")
                output.append({
                    **group, "resource": with_route(group.get("resource", {}), route, diagnostic), scope_key: scopes,
                })

        # Reserve the latest admitted timestamp before forwarding so a failed request
        # with a partly completed export cannot permit an inconsistent stop.
        for path, (registration, latest) in watermarks.items():
            if latest > registration.get("latest_admitted_ns", 0):
                self.project.require_ignored(path)
                updated = {**registration, "latest_admitted_ns": latest}
                write_json(path, updated)
                self.registrations.replace(path, updated)
        rollouts.save(proved)
        self.stats.update(counters)
        return {resource_key: output} if output else {}

    def match_record(self, attrs, start, end, selections, rollouts, parents, turns, counters, resolve_common):
        thread = attrs["conversation.id"]
        for _ in range(2):
            match, descendants = self.match(thread, start, end, selections, rollouts, parents, counters, resolve_common)
            if match is None:
                return None, {}
            path, registration, selection = match
            key = (path, selection["id"], thread)
            if key not in turns:
                try:
                    coverage = self.turn_coverage(registration, selection, descendants, rollouts, parents, resolve_common)
                except RolloutChanged:
                    parents.clear()
                    turns.clear()
                    continue
                observed = coverage.get(thread, NO_TURN_COVERAGE)
                turn_bounded = (
                    selection.get("start_turn_id") or selection.get("end_turn_id")
                    or (selection["id"] == registration["root_thread_id"] and registration.get("after_turn_id"))
                )
                turns[key] = None if turn_bounded and not observed.covered else observed
            if turns[key] is not None and turns[key].includes(attrs.get("turn.id"), start, end):
                return match, descendants
            break
        counters["unattributed_or_invalid"] += 1
        return None, {}

    def parent(self, thread, rollouts, parents, resolve_common):
        if thread not in parents:
            parents[thread] = rollouts.parent(thread, resolve_common)
        return parents[thread]

    def match(self, thread, start, end, selections, rollouts, parents, counters, resolve_common):
        descendants = {}
        registered = False
        for _ in range(MAX_PARENT_DEPTH):
            if thread in descendants:
                break
            choices = selections.get(thread, ())
            registered |= bool(choices)
            matches = [choice for choice in choices if self.in_range(choice[2], start, end, descendants)]
            if matches:
                # A nearer explicit registration owns its applicable interval,
                # even while OTLP is disabled or registration is still pending.
                if len(matches) == 1 and matches[0][1]["otel"] and "pending_after_turn_id" not in matches[0][1]:
                    return matches[0], descendants
                break
            parent = self.parent(thread, rollouts, parents, resolve_common)
            if parent is None:
                break
            parent_id, spawned = parent
            descendants[thread] = spawned
            thread = parent_id
        counters["outside_selection" if registered else "unresolved"] += 1
        return None, {}

    def turn_coverage(self, registration, selection, descendants, rollouts, parents, resolve_common):
        root = selection["id"]
        threads = {root, *descendants}
        if (parent := self.parent(root, rollouts, parents, resolve_common)) is not None:
            # A selected child can carry copied turns from its immediate parent.
            threads.add(parent[0])
        bounds = {**selection, "end_utc": selection["end_utc"] or OPEN_END}
        if root == registration["root_thread_id"] and registration.get("after_turn_id"):
            bounds["after_turn_id"] = registration["after_turn_id"]
        try:
            return rollouts.native_turns(root, bounds, threads, resolve_common)
        except (OSError, KeyError, TypeError, ValueError, OverflowError):
            return {}

    @staticmethod
    def in_range(selection: dict, start: int, end: int, descendants: dict[str, int]) -> bool:
        if not within_bounds(selection, start, end):
            return False
        lower = epoch_ns(selection["start_utc"])
        # Parent-to-child spawn times must be ordered inside the selected range.
        previous = start
        for child_started in descendants.values():
            if not lower <= child_started <= previous:
                return False
            previous = child_started
        return True

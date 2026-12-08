"""Validate and compare completed-field windows using integer nanoseconds."""

from .reference import UNIT

SECOND_NS = 1_000_000_000
HORIZON_NS = 24 * SECOND_NS
HALF_NS = HORIZON_NS // 2
PROTOCOL = {
    "id": "field-peak-v1", "horizon_ns": HORIZON_NS, "minimum_window_ns": SECOND_NS, "unit": UNIT,
}


class InsufficientFieldTrace(ValueError):
    """A completed-field trace cannot supply the required timing window."""


def peak(boundaries):
    if not isinstance(boundaries, list):
        raise ValueError("Incomplete completed-field trace.")
    if not boundaries:
        raise InsufficientFieldTrace("Incomplete completed-field trace.")
    previous_field, previous_ns = None, None
    for boundary in boundaries:
        if (not isinstance(boundary, (tuple, list)) or len(boundary) != 2
                or any(type(value) is not int or value < 0 for value in boundary)):
            raise ValueError("Unreadable completed-field boundary.")
        field, elapsed_ns = boundary
        if previous_field is None:
            if elapsed_ns != 0:
                raise ValueError("The initial completed-field boundary is missing.")
        elif field != previous_field + 1 or elapsed_ns <= previous_ns:
            raise ValueError("The trace skips a completed field or has a non-monotonic clock.")
        if previous_ns is not None and previous_ns >= HORIZON_NS:
            raise ValueError("The trace continued past the first field reaching the horizon.")
        previous_field, previous_ns = field, elapsed_ns

    if previous_ns < HORIZON_NS:
        raise InsufficientFieldTrace("The completed-field trace ended before 24 seconds.")
    eligible = len(boundaries) - (previous_ns > HORIZON_NS)
    best = None
    end = 1
    for start in range(eligible - 1):
        field, elapsed_ns = boundaries[start]
        while end < eligible and boundaries[end][1] - elapsed_ns < SECOND_NS:
            end += 1
        if end == eligible:
            break
        end_field, end_ns = boundaries[end]
        fields, duration = end_field - field, end_ns - elapsed_ns
        if best is None or fields * best["duration_ns"] > best["fields"] * duration:
            best = {
                "start_field": field, "end_field": end_field, "start_ns": elapsed_ns,
                "end_ns": end_ns, "fields": fields, "duration_ns": duration,
            }
    if best is None:
        raise InsufficientFieldTrace("The trace contains no full one-second window within 24 seconds.")
    return {
        **best,
        "fps": best["fields"] * SECOND_NS / best["duration_ns"],
        "observed_ns": previous_ns,
        "observed_fields": previous_field - boundaries[0][0],
    }

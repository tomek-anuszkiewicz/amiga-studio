"""Compare stored component benchmark attempts with a read-only timing reference."""

import argparse
from decimal import Decimal
from fractions import Fraction
import json
import math
from pathlib import Path
from statistics import median
import sys


SCHEMA_VERSION = 1
COMPARABILITY_FIELDS = ("workload", "protocol", "environment")
INITIAL_ADAPTIVE_SAMPLES = 3
MAXIMUM_ADAPTIVE_SAMPLES = 6
MAXIMUM_ADAPTIVE_ATTEMPTS = 2


def positive_integer(value):
    return type(value) is int and value > 0


def number(value):
    if type(value) not in (int, float, Decimal):
        return None
    try:
        return Fraction(str(value)) if isinstance(value, float) else Fraction(value)
    except (ValueError, OverflowError):
        return None


def same_metadata(left, right):
    if isinstance(left, dict) and isinstance(right, dict):
        return left.keys() == right.keys() and all(same_metadata(left[key], right[key]) for key in left)
    if isinstance(left, list) and isinstance(right, list):
        return len(left) == len(right) and all(same_metadata(a, b) for a, b in zip(left, right))
    if isinstance(left, bool) or isinstance(right, bool):
        return left is right
    return left == right


def comparison_metadata(entry, field):
    metadata = entry.get(field)
    if field == "environment" and isinstance(metadata, dict):
        # Older reports include a manually supplied label.
        return {key: value for key, value in metadata.items() if key != "setup"}
    return metadata


def valid_workload(reference):
    if not isinstance(reference, dict):
        return False
    metadata = [comparison_metadata(reference, field) for field in COMPARABILITY_FIELDS]
    if not all(isinstance(value, dict) and value for value in metadata):
        return False
    workload, protocol = reference["workload"], reference["protocol"]
    unit = workload.get("unit")
    return (isinstance(unit, str) and bool(unit.strip())
            and positive_integer(workload.get("expected_units"))
            and positive_integer(protocol.get("sample_count"))
            and ("maximum_sample_count" not in protocol
                 or (protocol["sample_count"] == INITIAL_ADAPTIVE_SAMPLES
                     and positive_integer(protocol["maximum_sample_count"])
                     and protocol["maximum_sample_count"] == MAXIMUM_ADAPTIVE_SAMPLES)))


def timing_limits(reference):
    baseline, lower, upper, max_spread = (
        number(reference.get(field))
        for field in ("reference_ns", "lower_percent", "upper_percent", "max_spread_percent")
    )
    if None not in (baseline, lower, upper, max_spread) and baseline > 0 and lower <= 0 <= upper and max_spread >= 0:
        return baseline, lower, upper, max_spread
    return None


def sample_times(samples, expected_units):
    elapsed_per_unit = []
    wrong_work = []
    for index, sample in enumerate(samples, 1):
        if not isinstance(sample, dict):
            continue
        batches, units = sample.get("batches"), sample.get("units")
        if not positive_integer(batches) or type(units) is not int:
            continue
        if units != batches * expected_units:
            wrong_work.append(index)
            continue
        elapsed = number(sample.get("elapsed_ns"))
        if elapsed is not None and elapsed > 0:
            elapsed_per_unit.append(elapsed / units)
    return elapsed_per_unit, wrong_work


def report_metric(value):
    try:
        return float(value)
    except OverflowError:
        return str(value)


def assess_timing(times, limits):
    baseline, lower, upper, max_spread = limits
    low, middle, high = min(times), median(times), max(times)
    delta = 100 * (middle - baseline) / baseline
    spread = 100 * (high - low) / middle
    if spread > max_spread:
        status, reason = "disturbed", "sample_spread"
    elif delta < lower:
        status, reason = "clean", "below_band"
    elif delta > upper:
        status, reason = "clean", "above_band"
    else:
        status, reason = "clean", "within_band"
    return {
        "status": status,
        "reason": reason,
        "timing": {
            "min_ns_per_unit": report_metric(low),
            "median_ns_per_unit": report_metric(middle),
            "max_ns_per_unit": report_metric(high),
            "spread_percent": report_metric(spread),
            "delta_percent": report_metric(delta),
        },
    }


def assess_measurement(reference, attempt, expected_count=None):
    report = {"status": "unverified", "reason": "invalid_attempt"}
    if not isinstance(attempt, dict):
        return report, []
    status = attempt.get("status")
    if status == "incorrect":
        return dict(report, status="incorrect", reason="incorrect_work"), []
    if status == "unverified":
        return dict(report, reason="runner_unverified"), []
    if status != "ok":
        return report, []
    if not valid_workload(reference):
        return dict(report, reason="missing_reference" if reference is None else "invalid_reference"), []
    expected = reference
    if expected_count is not None:
        protocol = {**reference["protocol"], "sample_count": expected_count}
        del protocol["maximum_sample_count"]
        expected = dict(reference, protocol=protocol)
    mismatched = [field for field in COMPARABILITY_FIELDS
                  if not same_metadata(comparison_metadata(expected, field), comparison_metadata(attempt, field))]
    if expected_count is not None and "protocol" not in mismatched:
        if not positive_integer(attempt["protocol"]["sample_count"]):
            mismatched.append("protocol")
    if mismatched:
        return dict(report, reason="incompatible_attempt", mismatched_fields=mismatched), []
    samples = attempt.get("samples")
    if not isinstance(samples, list):
        return dict(report, reason="invalid_samples"), []
    times, wrong_work = sample_times(samples, reference["workload"]["expected_units"])
    if wrong_work:
        return dict(report, status="incorrect", reason="unexpected_work_count", sample_numbers=wrong_work), []
    if len(samples) != expected["protocol"]["sample_count"]:
        return dict(report, reason="unexpected_sample_count"), []
    if len(times) != len(samples):
        return dict(report, reason="invalid_samples"), []
    return {"status": "measured", "reason": "validated_samples"}, times


def assess_attempt(reference, limits, attempt):
    report, times = assess_measurement(reference, attempt)
    if times:
        report = assess_timing(times, limits) if limits is not None else {
            "status": "unverified", "reason": "invalid_reference",
        }
    return dict(report, input=attempt)


def candidate_identity(measurement):
    revision, dirty, build = (measurement.get(field) for field in ("base_revision", "working_changes", "build"))
    if not isinstance(revision, str) or not revision or type(dirty) is not bool or not isinstance(build, dict):
        return None
    digest, profile = build.get("executable_sha256"), build.get("profile")
    if not isinstance(digest, str) or not digest or not isinstance(profile, dict) or not profile:
        return None
    return [revision, dirty, digest, profile]


def attempt_measurements(attempt):
    if isinstance(attempt, dict) and set(attempt) == {"measurements"}:
        return attempt["measurements"]
    return [attempt]


def assess_adaptive_attempt(reference, limits, attempt):
    report = {"input": attempt, "status": "unverified", "reason": "invalid_attempt"}
    measurements = attempt_measurements(attempt)
    if not isinstance(measurements, list) or not measurements:
        return report

    observations = []
    times = []
    identity = None
    continuous = True
    for index, measurement in enumerate(measurements):
        count = 1 if index else INITIAL_ADAPTIVE_SAMPLES
        observed, measured_times = assess_measurement(reference, measurement, count)
        if observed["status"] == "measured":
            measured_identity = candidate_identity(measurement)
            if not index:
                identity = measured_identity
            elif identity is None or not same_metadata(identity, measured_identity):
                observed = {"status": "unverified", "reason": "incompatible_attempt",
                            "mismatched_fields": ["candidate_identity"]}
        continuous = continuous and observed["status"] == "measured"
        if continuous:
            times.extend(measured_times)
        observations.append(observed)

    # Keep the earlier windows when a later measurement cannot be used.
    windows = []
    if limits is not None:
        for end in range(INITIAL_ADAPTIVE_SAMPLES, min(len(times), MAXIMUM_ADAPTIVE_SAMPLES) + 1):
            start = end - INITIAL_ADAPTIVE_SAMPLES
            windows.append(dict(assess_timing(times[start:end], limits), sample_numbers=list(range(start + 1, end + 1))))
    report.update(measurements=observations, windows=windows, sample_count=len(times))
    incorrect = next((row for row in observations if row["status"] == "incorrect"), None)
    if incorrect is not None:
        return dict(report, status="incorrect", reason=incorrect["reason"])
    unverified = next((row for row in observations if row["status"] == "unverified"), None)
    if unverified is not None:
        return dict(report, reason=unverified["reason"])
    if len(times) > MAXIMUM_ADAPTIVE_SAMPLES:
        return dict(report, reason="unexpected_sample_count")
    if limits is None:
        return dict(report, reason="invalid_reference")

    # Select a window based on spread before interpreting deviations from the reference.
    clean = [window for window in windows if window["status"] == "clean"]
    if len({window["reason"] for window in clean}) > 1:
        return dict(report, reason="contradictory_windows")
    return dict(report, **(clean[0] if clean else windows[-1]))


def case_verdict(reference, limits, attempts, max_attempts, adaptive=False):
    if any(row["status"] == "incorrect" for row in attempts):
        return "failed", "incorrect_work"
    if reference is None:
        return "unverified", "missing_reference"
    if limits is None:
        return "unverified", "invalid_reference"
    if not attempts:
        return "unverified", "missing_attempt"
    if len(attempts) > max_attempts:
        return "unverified", "attempt_limit_exceeded"
    if any(row["reason"] == "incompatible_attempt" for row in attempts):
        return "unverified", "incompatible_attempt"
    if any(row["reason"] in ("invalid_attempt", "unexpected_sample_count", "invalid_samples") for row in attempts):
        return "unverified", "invalid_attempt_data"
    if adaptive and (reason := adaptive_failure(attempts)) is not None:
        return "unverified", reason
    clean = [row["reason"] for row in attempts if row["status"] == "clean"]
    if not clean:
        return "unverified", "no_clean_attempt"
    if len(set(clean)) > 1:
        return "unverified", "contradictory_attempts"
    if clean[0] == "within_band":
        return "passed", "within_band"
    if len(clean) < 2:
        return "unverified", "needs_confirmation"
    return "failed", "confirmed_speedup" if clean[0] == "below_band" else "confirmed_slowdown"


def assess_case(reference, series, max_attempts):
    if not isinstance(series, list):
        return {"status": "unverified", "reason": "invalid_attempt_list", "reference": reference,
                "attempts": [{"status": "unverified", "reason": "invalid_attempt_list", "input": series}]}
    limits = timing_limits(reference) if valid_workload(reference) else None
    adaptive = limits is not None and "maximum_sample_count" in reference["protocol"]
    if adaptive and max_attempts > MAXIMUM_ADAPTIVE_ATTEMPTS:
        limits = None
    assess = assess_adaptive_attempt if adaptive else assess_attempt
    attempts = [assess(reference, limits, attempt) for attempt in series]
    status, reason = case_verdict(reference, limits, attempts, max_attempts, adaptive)
    return {"status": status, "reason": reason, "reference": reference, "attempts": attempts}


def adaptive_failure(attempts):
    if any(row["reason"] == "contradictory_windows" for row in attempts):
        return "contradictory_windows"
    if any(row["reason"] == "runner_unverified" for row in attempts):
        return "runner_unverified"
    assessed = [row for row in attempts if row["status"] in ("clean", "disturbed")]
    if len(assessed) > 1:
        first, second = (row["input"] for row in assessed[:2])
        first_identity = candidate_identity(attempt_measurements(first)[0])
        second_identity = candidate_identity(attempt_measurements(second)[0])
        if first_identity is None or not same_metadata(first_identity, second_identity):
            return "incompatible_attempt"
    return None


def document_cases(document, name):
    if (not isinstance(document, dict) or type(document.get("schema_version")) is not int
            or document["schema_version"] != SCHEMA_VERSION):
        raise ValueError(f"Unsupported {name} schema version.")
    cases = document.get("cases")
    if not isinstance(cases, dict) or not all(isinstance(key, str) and key.strip() for key in cases):
        raise ValueError(f"The {name} must have a cases object with nonempty case IDs.")
    return cases


def compare(reference, attempts):
    """Return every case verdict and its evidence. Invalid document headers raise ValueError."""
    required_cases = document_cases(reference, "reference")
    measured_cases = document_cases(attempts, "attempts")
    max_attempts = reference.get("max_attempts")
    if not positive_integer(max_attempts):
        raise ValueError("The reference must specify a positive max_attempts.")

    cases = {case_id: assess_case(required_cases.get(case_id), measured_cases.get(case_id, []), max_attempts)
             for case_id in sorted(required_cases.keys() | measured_cases.keys())}
    statuses = {case["status"] for case in cases.values()}
    if "failed" in statuses:
        status, reason = "failed", "case_failed"
    elif "unverified" in statuses:
        status, reason = "unverified", "case_unverified"
    elif not cases:
        status, reason = "unverified", "empty_selection"
    else:
        status, reason = "passed", "all_cases_passed"
    return {"schema_version": SCHEMA_VERSION, "status": status, "reason": reason,
            "max_attempts": max_attempts, "cases": cases}


def unique_fields(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("A JSON object contains duplicate fields.")
    return result


def reject_non_finite(value):
    raise ValueError(f"Non-finite JSON number {value}.")


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"), parse_float=Decimal,
                      parse_constant=reject_non_finite, object_pairs_hook=unique_fields)


def report_decimal(value):
    # Keep the exact decimal as text when JSON's usual floating-point reader would round it.
    approximate = float(value)
    if math.isfinite(approximate) and Decimal(str(approximate)) == value:
        return approximate
    return str(value)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", required=True, type=Path)
    parser.add_argument("--attempts", required=True, type=Path)
    parser.add_argument("--report", type=Path, help="Create a new JSON report file instead of writing to stdout.")
    args = parser.parse_args(argv)
    try:
        report = compare(read_json(args.reference), read_json(args.attempts))
    except (OSError, ValueError) as error:
        report = {"schema_version": SCHEMA_VERSION, "status": "unverified", "reason": "invalid_input",
                  "detail": str(error), "cases": {}}

    content = json.dumps(report, indent=2, default=report_decimal, allow_nan=False) + "\n"
    try:
        if args.report is None:
            sys.stdout.write(content)
        else:
            with args.report.open("x", encoding="utf-8") as output:
                output.write(content)
    except OSError as error:
        print(f"Cannot write the comparison report: {error}", file=sys.stderr)
        return 2
    return int(report["status"] != "passed")


if __name__ == "__main__":
    sys.exit(main())

"""Validate approved peak component references and compare exact time per unit."""

from decimal import Decimal
from fractions import Fraction
import json

from component_performance_compare import reject_non_finite, same_metadata, unique_fields
from performance_evidence import ordinary_build_settings


CPU_CASE = "cpu/rle_roundtrip"


def finite_decimal(value):
    if type(value) not in (int, float, str, Decimal):
        raise ValueError("Reference values and acceptance bands must be finite numbers.")
    try:
        number = Decimal(str(value))
    except ArithmeticError as error:
        raise ValueError("Invalid reference number.") from error
    if not number.is_finite():
        raise ValueError("Reference values and acceptance bands must be finite numbers.")
    return Fraction(number)


def acceptance_band(case_id, row):
    minimum = finite_decimal(row.get("lower_percent"))
    maximum = finite_decimal(row.get("upper_percent"))
    if not -100 < minimum < 0 < maximum:
        raise ValueError(f"{case_id} has an invalid time-per-unit acceptance band.")
    approved_percent = 10 if case_id == CPU_CASE else 5
    if (minimum, maximum) != (-approved_percent, approved_percent):
        raise ValueError(f"{case_id} requires the approved inclusive ±{approved_percent}% band.")
    baseline = finite_decimal(row.get("reference_ns"))
    if baseline <= 0:
        raise ValueError(f"{case_id} requires a positive reference time per unit.")
    return baseline * (100 + minimum) / 100, baseline * (100 + maximum) / 100


def validate_reference(reference, cases, catalog, protocol):
    if (not isinstance(reference, dict) or type(reference.get("schema_version")) is not int
            or reference["schema_version"] != 1):
        raise ValueError("Unsupported component reference schema.")
    if (reference.get("status") != "approved" or not isinstance(reference.get("id"), str)
            or not reference["id"].strip()):
        raise ValueError("Component reference approval or identity is missing.")
    if reference.get("protocol") != protocol:
        raise ValueError("Component reference protocol differs from the measurement protocol.")
    rows = reference.get("cases")
    if not isinstance(rows, dict) or rows.keys() - catalog.keys():
        raise ValueError("Component reference has an invalid case selection.")
    for case_id in cases:
        validate_reference_case(reference, case_id)


def read_json(path, *, exact=False):
    return parse_json(path.read_bytes(), exact=exact)


def parse_json(data, *, exact=False):
    return json.loads(data, parse_float=Decimal if exact else float,
                      parse_constant=reject_non_finite, object_pairs_hook=unique_fields)


def validate_reference_case(reference, case_id):
    row = reference["cases"].get(case_id)
    if not isinstance(row, dict):
        raise ValueError(f"Component reference is missing {case_id}.")
    acceptance_band(case_id, row)
    if not isinstance(row.get("evidence"), list) or not row["evidence"]:
        raise ValueError(f"{case_id} has no reference evidence.")


def comparison_workload(workload):
    if not isinstance(workload, dict) or not isinstance(workload.get("fixture"), dict):
        return workload
    # The source file fingerprint remains in the retained preparation and measured inputs.
    return {**workload, "fixture": {key: value for key, value in workload["fixture"].items()
                                   if key != "source_sha256"}}


def validate_build(inputs):
    artifact = inputs.get("artifact")
    settings = ordinary_build_settings(artifact, cargo_profile="bench", features=[])
    environment = inputs.get("environment")
    if (not isinstance(environment, dict) or environment.get("local_build_overrides_present") is not False
            or environment.get("cargo_profile") != "bench" or environment.get("profile") != artifact["profile"]
            or any(environment.get(key) != value for key, value in settings.items())):
        raise ValueError("Component build settings differ from the ordinary artifact receipt.")


def validate_compatibility(case_id, row, inputs, protocol):
    validate_build(inputs)
    if not same_metadata(inputs.get("protocol"), protocol):
        raise ValueError(f"{case_id} reference has an incompatible measurement protocol.")
    if not same_metadata(comparison_workload(row.get("workload")), comparison_workload(inputs["workload"])):
        raise ValueError(f"{case_id} reference has a different fixture, work count or unit.")
    if not same_metadata(row.get("environment"), inputs["environment"]):
        raise ValueError(f"{case_id} reference has incompatible build settings or launch mode.")


def comparison(case_id, row, peak):
    lower, upper = acceptance_band(case_id, row)
    measured = Fraction(peak["execution_ns"], peak["verified_units"])
    if measured < lower:
        return "failed", "time below the approved range"
    if measured > upper:
        return "failed", "time above the approved range"
    return "passed", "time within the approved range"

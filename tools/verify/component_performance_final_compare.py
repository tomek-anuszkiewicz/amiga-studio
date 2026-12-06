"""Validate approved final component references and compare exact time per unit."""

from decimal import Decimal
from fractions import Fraction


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
    if case_id == CPU_CASE and (minimum, maximum) != (-10, 10):
        raise ValueError(f"{case_id} requires the approved inclusive ±10% band.")
    baseline = finite_decimal(row.get("reference_ns"))
    if baseline <= 0:
        raise ValueError(f"{case_id} requires a positive reference time per unit.")
    return baseline * (100 + minimum) / 100, baseline * (100 + maximum) / 100


def validate_reference(reference, cases, catalog, protocol):
    if (not isinstance(reference, dict) or type(reference.get("schema_version")) is not int
            or reference["schema_version"] != 1):
        raise ValueError("Unsupported final component reference schema.")
    if (reference.get("status") != "approved" or not isinstance(reference.get("id"), str)
            or not reference["id"].strip()):
        raise ValueError("Final component reference approval or identity is missing.")
    if reference.get("protocol") != protocol:
        raise ValueError("Final component reference protocol differs from the measurement protocol.")
    rows = reference.get("cases")
    if not isinstance(rows, dict) or rows.keys() - catalog.keys():
        raise ValueError("Final component reference has an invalid case selection.")
    for case_id in cases:
        row = rows.get(case_id)
        if not isinstance(row, dict):
            raise ValueError(f"Final component reference is missing {case_id}.")
        acceptance_band(case_id, row)
        if not isinstance(row.get("evidence"), list) or not row["evidence"]:
            raise ValueError(f"{case_id} has no reference evidence.")


def validate_compatibility(case_id, row, inputs):
    if row.get("workload") != inputs["workload"]:
        raise ValueError(f"{case_id} reference has a different fixture, work count or unit.")
    if (inputs["environment"]["local_build_overrides_present"]
            or row.get("environment") != inputs["environment"]):
        raise ValueError(f"{case_id} reference has incompatible build settings or launch mode.")


def comparison(case_id, row, peak):
    lower, upper = acceptance_band(case_id, row)
    measured = Fraction(peak["execution_ns"], peak["verified_units"])
    if measured < lower:
        return "failed", "time below the approved range"
    if measured > upper:
        return "failed", "time above the approved range"
    return "passed", "time within the approved range"

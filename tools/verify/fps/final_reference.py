"""Read the approved peak FPS references and evaluate their inclusive band."""

import hashlib
import json

from .execution import positive_number

TOLERANCE = 0.05
UNIT = "fields/s"


def unique_keys(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"Duplicate peak FPS reference key {key!r}.")
        result[key] = value
    return result


def load(path):
    try:
        content = path.read_bytes()
    except FileNotFoundError:
        raise ValueError("The approved peak FPS reference file is missing.") from None
    data = json.loads(content, object_pairs_hook=unique_keys)
    if not isinstance(data, dict) or type(data.get("schema")) is not int or data["schema"] != 1:
        raise ValueError("The peak FPS reference schema is incompatible.")
    cases = data.get("cases")
    if not isinstance(cases, dict):
        raise ValueError("The peak FPS reference has no case records.")
    return cases, hashlib.sha256(content).hexdigest()


def compatibility(inputs):
    return {key: value for key, value in inputs.items() if key != "artifact"}


def validate(case_id, record, inputs):
    if not isinstance(record, dict):
        raise ValueError(f"{case_id} has no approved peak FPS reference.")
    if (record.get("approved") is not True or not isinstance(record.get("approval"), str)
            or not record["approval"].strip()):
        raise ValueError(f"{case_id} has no recorded peak FPS reference approval.")
    if (not positive_number(record.get("fps")) or record.get("unit") != UNIT
            or record.get("tolerance") != TOLERANCE):
        raise ValueError(f"{case_id} has an invalid peak FPS value, unit or tolerance.")
    if record.get("inputs") != compatibility(inputs) or not isinstance(record.get("runtime"), dict):
        raise ValueError(f"{case_id} peak FPS reference inputs are incompatible.")


def compare(case_id, result, record, reference_digest):
    validate(case_id, record, result["inputs"])
    reference = {**record, "file_sha256": reference_digest}
    result["reference"] = reference
    if record["runtime"] != result["runtime"]:
        result.update(verdict="unverified", reason="The observed Game runtime differs from the reference.")
        return
    baseline = reference["fps"]
    fps = result["peak"]["fps"]
    minimum, maximum = baseline * (1 - TOLERANCE), baseline * (1 + TOLERANCE)
    result["comparison"] = {
        "minimum_fps": minimum, "maximum_fps": maximum, "change_percent": 100 * (fps / baseline - 1),
    }
    if minimum <= fps <= maximum:
        result.update(verdict="passed", reason=None)
    else:
        result.update(verdict="failed", reason="Peak FPS is outside the approved inclusive 5% band.")

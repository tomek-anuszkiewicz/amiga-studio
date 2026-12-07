"""Provide reference records for component measurement and comparison tests."""

import component_performance_peak as peak


CPU = "cpu/rle_roundtrip"
CHIP = "BLT-01"


def reference_record(workload=None, environment=None):
    return {
        "workload": workload or {"unit": "block round trip"},
        "environment": environment or {"local_build_overrides_present": False, "launch_mode": "native"},
        "reference_ns": "100",
        "lower_percent": -10,
        "upper_percent": 10,
        "evidence": ["calibration fixture"],
    }


def reference_document(record=None):
    return {
        "schema_version": 1, "id": "test reference", "status": "approved",
        "protocol": dict(peak.PROTOCOL),
        "cases": {CPU: record or reference_record()},
    }

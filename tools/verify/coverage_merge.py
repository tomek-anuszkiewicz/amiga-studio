"""Combine ordinary Rust coverage from independent LLVM object exports."""

from collections import defaultdict
from itertools import chain, groupby
import json


EXPORT_TYPE = "llvm.coverage.json.export"
MAX_JSON_COUNT = (1 << 63) - 1
CODE, SKIPPED, GAP = 0, 2, 3
METRICS = ("lines", "functions", "instantiations", "regions", "branches", "mcdc")


def _read_export(path):
    document = json.loads(path.read_bytes())
    if document["type"] != EXPORT_TYPE or not document["version"].startswith(("2.", "3.")):
        raise ValueError(f"Unsupported LLVM coverage export format in {path}")
    data, = document["data"]
    if any(item.get("branches") or item.get("expansions") or item.get("mcdc_records")
           for item in data["files"]):
        raise ValueError(f"Unsupported branch, expansion or MC/DC coverage in {path}")
    return document["version"], data


def _geometry(region):
    return region[:4], region[5:]


def _add_counts(first, second):
    # LLVM exports unsigned counters capped at the JSON format's signed limit.
    # A saturated input already lost its exact count.
    return min(MAX_JSON_COUNT, first + second)


def _merge_functions(data, functions, filenames, path):
    seen = set()
    for function in data["functions"]:
        name = function["name"]
        # LLVM applies its filename filter to file reports only.
        if not filenames.intersection(function["filenames"]):
            continue
        regions = function["regions"]
        if (len(function["filenames"]) != 1 or not regions or function.get("branches") or
                function.get("mcdc_records") or any(
                    len(row) != 8 or row[5:7] != [0, 0] or row[7] not in (CODE, SKIPPED, GAP) or
                    tuple(row[:2]) >= tuple(row[2:4]) for row in regions)):
            raise ValueError(f"Unsupported ordinary Rust coverage mapping for {name} in {path}")
        if name in seen:
            raise ValueError(f"Duplicate coverage mapping for {name} in {path}")
        seen.add(name)
        previous = functions.get(name)
        if previous is None:
            functions[name] = function
            continue

        # rustc emits the same mapping with zero counters for unused copies of
        # this instance. Matching the entire mapping also preserves zero-count
        # regions inside executed functions and excludes unrelated instances.
        if (previous["filenames"] != function["filenames"] or len(previous["regions"]) != len(regions) or
                any(_geometry(old) != _geometry(new) for old, new in zip(previous["regions"], regions))):
            raise ValueError(f"Conflicting coverage mappings for {name} in {path}")
        previous["count"] = _add_counts(previous["count"], function["count"])
        for old, new in zip(previous["regions"], regions):
            old[4] = _add_counts(old[4], new[4])


def _segments(regions):
    # LLVM combines coincident regions of the same kind and prefers code
    # over skipped or gap regions at identical coordinates.
    kinds = defaultdict(lambda: defaultdict(int))
    for line, col, end_line, end_col, count, _, _, kind in regions:
        counts = kinds[((line, col), (end_line, end_col))]
        counts[kind] = _add_counts(counts[kind], count)
    starts = defaultdict(list)
    positions = set()
    for (start, end), counts in kinds.items():
        kind = min(counts)
        starts[start].append((end, counts[kind], kind))
        positions.update((start, end))

    # Follow the innermost active mapping, restoring the enclosing mapping
    # when a nested region ends. Segments carry state up to the next position.
    active = []
    segments = []
    for position in sorted(positions):
        active = [region for region in active if region[0] > position]
        beginning = starts.get(position, ())
        active.extend(sorted(beginning, reverse=True))
        _, count, kind = active[-1] if active else (position, 0, SKIPPED)
        has_count = kind != SKIPPED
        is_entry = bool(beginning) and kind != GAP
        segment = [*position, count if has_count else 0, has_count, is_entry, kind == GAP]
        if is_entry or not segments or segments[-1][4] or segment[2:] != segments[-1][2:]:
            segments.append(segment)
    return segments


def _line_counts(segments):
    # LLVM counts lines once within a function. A mapping can start on the
    # line or continue from the preceding line, unless a skip starts the line.
    mapped = covered = 0
    previous_line = 0
    wrapped = [0, 0, 0, False, False, False]
    for line, group in groupby(segments, key=lambda segment: segment[0]):
        current = list(group)
        if wrapped[3]:
            between = line - previous_line - 1
            mapped += between
            covered += between * (wrapped[2] > 0)
        entries = [segment for segment in current if segment[3] and segment[4]]
        starts_skip = not current[0][3] and current[0][4]
        if entries or (wrapped[3] and not starts_skip):
            mapped += 1
            covered += bool(wrapped[2] or any(segment[2] and not segment[5] for segment in entries))
        previous_line, wrapped = line, current[-1]
    return mapped, covered


def _summary(counts):
    summary = {}
    for name in METRICS:
        count, covered = counts.get(name, (0, 0))
        metric = {"count": count, "covered": covered,
                  "percent": covered / count * 100 if count else 0}
        if name in ("regions", "branches", "mcdc"):
            metric["notcovered"] = count - covered
        summary[name] = metric
    return summary


def _file_summary(functions):
    groups = defaultdict(list)
    for function in functions:
        regions = function["regions"]
        groups[tuple(regions[0][:2])].append(function)
    counts = defaultdict(lambda: [0, 0])
    for instances in groups.values():
        counts["functions"][0] += 1
        counts["functions"][1] += any(function["count"] for function in instances)
        counts["instantiations"][0] += len(instances)
        counts["instantiations"][1] += sum(function["count"] > 0 for function in instances)
        lines, regions = [], []
        for function in instances:
            lines.append(_line_counts(_segments(function["regions"])))
            code = [region for region in function["regions"] if region[7] == CODE]
            regions.append((len(code), sum(region[4] > 0 for region in code)))
        # Match llvm-cov's summary for distinct instantiations of one function.
        # Identical instantiations across programs have already been combined.
        for name, instances_counts in (("lines", lines), ("regions", regions)):
            for index, value in enumerate(map(max, zip(*instances_counts))):
                counts[name][index] += value
    return _summary(counts)


def merge_reports(exports, destination):
    """Write a single detailed report from one LLVM JSON input per object."""
    if not exports or len(set(exports)) != len(exports):
        raise ValueError("Coverage merge requires distinct LLVM exports")
    version = None
    functions = {}
    filenames = set()
    for path in exports:
        input_version, data = _read_export(path)
        if version is not None and version != input_version:
            raise ValueError(f"Inconsistent LLVM coverage export version in {path}")
        version = input_version
        input_files = {item["filename"] for item in data["files"]}
        filenames.update(input_files)
        _merge_functions(data, functions, input_files, path)

    ordered_functions = [functions[name] for name in sorted(functions)]
    by_file = defaultdict(list)
    for function in ordered_functions:
        by_file[function["filenames"][0]].append(function)

    files = []
    for filename in sorted(filenames):
        file_functions = by_file[filename]
        regions = chain.from_iterable(function["regions"] for function in file_functions)
        files.append({"filename": filename, "branches": [], "expansions": [], "mcdc_records": [],
                      "segments": _segments(regions), "summary": _file_summary(file_functions)})
    totals = _summary({name: [sum(item["summary"][name][key] for item in files) for key in ("count", "covered")]
                       for name in METRICS})
    entry = {"files": files, "functions": ordered_functions, "totals": totals}
    with destination.open("x", encoding="utf-8", newline="\n") as output:
        json.dump({"data": [entry], "type": EXPORT_TYPE, "version": version}, output, separators=(",", ":"))
        output.write("\n")

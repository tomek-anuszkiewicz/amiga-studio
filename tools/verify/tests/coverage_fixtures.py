"""Provide synthetic LLVM coverage documents and selected test scopes."""

import json
from pathlib import Path
import sys

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import coverage_run


REPORTS = ("coverage.json", "summary.json", "gaps.md")


def write_json(path, document):
    path.write_text(json.dumps(document), encoding="utf-8")


def scope(root, packages, *, workspace=False):
    return {"test_packages": sorted(packages), "full_workspace": workspace,
            "source_files": "current production source in selected ordinary packages",
            "build_target": str(root / coverage_run.TARGET), "compilation_target": "fixture-target"}


def llvm_document(sources):
    summary = {name: {"count": 4, "covered": 3, "percent": 75}
               for name in ("lines", "functions", "regions")}
    files = [{"filename": str(source), "summary": summary,
              "segments": [[10, 1, 0, True, True, False], [10, 8, 0, False, False, False]]}
             for source in sources]
    functions = [{"name": "fixture", "filenames": [item["filename"]], "count": 0,
                  "regions": [[10, 1, 10, 8, 0, 0, 0, 0]]} for item in files]
    return {"data": [{"totals": summary, "files": files, "functions": functions}]}

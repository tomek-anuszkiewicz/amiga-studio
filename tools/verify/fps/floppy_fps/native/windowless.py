"""Build and run the native windowless floppy benchmark."""

import json
from pathlib import Path

from ...execution import command, find_executable


def build_example():
    output = command(["cargo", "build", "--locked", "--release", "-p", "save_state",
                      "--example", "floppy_fps", "--message-format=json-render-diagnostics"],
                     build_wasm=False)
    return Path(find_executable(output, "floppy_fps"))


def measure(executable, workload):
    return json.loads(command([executable, workload], timeout=30, windows_process_tree=True))

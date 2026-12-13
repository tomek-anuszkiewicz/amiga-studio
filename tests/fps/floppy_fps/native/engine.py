"""Build and run the native Floppy FPS floppy benchmark."""

import json
from pathlib import Path

from ...execution import SAMPLE_TIMEOUT, command, find_executable


def build_example():
    output = command(["cargo", "build", "--locked", "--release", "-p", "machine_loop",
                      "--example", "floppy_fps", "--message-format=json-render-diagnostics"],
                     build_wasm=False)
    return Path(find_executable(output, "floppy_fps"))


def measure(executable, workload):
    return json.loads(command([str(executable), workload, "--peak"], timeout=SAMPLE_TIMEOUT, windows_process_tree=True))

"""Build the native application for E2E cases and retain case evidence."""

from contextlib import contextmanager
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[2]
NATIVE_BUILD = [
    "cargo", "build", "--release", "--locked", "-p", "gui", "--bin", "amiga-studio",
    "--message-format=json-render-diagnostics",
]


def build_native(*, features=("native-app-tests",)):
    command = [*NATIVE_BUILD]
    if features:
        command.extend(("--features", ",".join(features)))
    result = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE,
                            encoding="utf-8", errors="replace")
    binary = None
    for line in result.stdout.splitlines():
        message = json.loads(line)
        if message["reason"] == "compiler-message":
            print(message["message"]["rendered"] or message["message"]["message"], file=sys.stderr)
        if message["reason"] == "compiler-artifact" and message["target"]["name"] == "amiga-studio":
            binary = message.get("executable")
    result.check_returncode()
    if binary is None:
        raise ValueError("Cargo did not report the native test executable")
    return ROOT / binary


def evidence_directory(name):
    parent = ROOT / ".agent/tmp/e2e"
    parent.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix=f"{name}-", dir=parent))
    print(f"Evidence directory {directory.relative_to(ROOT)}", flush=True)
    return directory


class Window:
    def __init__(self, process, directory):
        self.process = process
        self.directory = directory

    def request(self, action, **arguments):
        request = self.directory / "request.json"
        temporary = request.with_suffix(".pending")
        temporary.write_text(json.dumps({"action": action, **arguments}), encoding="utf-8")
        temporary.replace(request)
        reply = self.directory / "reply.json"
        deadline = time.monotonic() + 15
        while True:
            try:
                data = json.loads(reply.read_text(encoding="utf-8"))
                reply.unlink()
            except (FileNotFoundError, PermissionError):
                pass
            else:
                break
            if self.process.poll() is not None:
                raise RuntimeError(f"Native application exited during {action}: {self.process.returncode}")
            if time.monotonic() >= deadline:
                raise TimeoutError(f"No native response to {action}")
            time.sleep(0.01)
        if "Err" in data:
            raise RuntimeError(f"{action}: {data['Err']}")
        return data["Ok"]

    def click(self, label, *, contains=False):
        deadline = time.monotonic() + 10
        while True:
            try:
                self.request("click", label=label, contains=contains)
                return
            except RuntimeError as error:
                if "Enabled control" not in str(error) or time.monotonic() >= deadline:
                    raise
                time.sleep(0.05)

    def wait(self, **expected):
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            state = self.request("status")
            if state["error"]:
                raise RuntimeError(state["error"])
            if all(state[key] == value for key, value in expected.items()):
                return state
        raise TimeoutError(f"Expected {expected}, observed {state}")


@contextmanager
def native_window(executable, directory, mode, *, log_name="native.log"):
    with (directory / log_name).open("w", encoding="utf-8") as log:
        process = subprocess.Popen([executable, "--test-native-e2e", directory, mode],
                                   cwd=ROOT, stdout=log, stderr=subprocess.STDOUT)
        try:
            window = Window(process, directory)
            yield window
            window.request("close")
            if process.wait(timeout=15) != 0:
                raise RuntimeError(f"Native application exited with status {process.returncode}")
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=15)

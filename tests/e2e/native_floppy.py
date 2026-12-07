"""Prepare private media and drive a visible native floppy application session."""

import json
from pathlib import Path
import shutil
import subprocess
import sys
import time

from PIL import Image

from native_support import ROOT, native_window


DRIVE_TIMEOUT = 15
POINTER_SAMPLES = {
    "workbench": ((0, 2, 0x000000), (2, 2, 0xAABBCC), (10, 2, 0xAABBCC),
                  (2, 4, 0xDD2222), (8, 4, 0xDD2222), (4, 6, 0xDD2222), (14, 16, 0xDD2222)),
    "xcopy-ndos": ((0, 0, 0x0099EE), (8, 0, 0x0099EE), (0, 2, 0x0044BB),
                   (2, 2, 0x0077DD), (6, 4, 0x0099EE), (6, 8, 0x0077DD), (10, 16, 0x0044BB)),
}


def media(case, directory, action, *, protected=False):
    command = [sys.executable, ROOT / "tests/e2e/floppy_copy_media.py", action, case, directory]
    if protected:
        command.append("--protected")
    return subprocess.run(command, cwd=ROOT, capture_output=True, encoding="utf-8", check=False)


def prepare_library(case, directory):
    result = media(case, directory, "prepare")
    if result.returncode:
        raise ValueError(f"Fixture preparation did not finish\n{result.stdout}{result.stderr}")
    root = directory / "library"
    kickstart = root / "kickstarts"
    kickstart.mkdir(parents=True)
    shutil.copyfile(directory / "kickstart.rom", kickstart / "kickstart.rom")
    game = root / case
    managed = game / "disks"
    managed.mkdir(parents=True)
    for name in ("boot", "source", "target"):
        shutil.copyfile(directory / f"{name}.adf", managed / f"{name}.adf")
    startup = ["boot", None, None, None] if case == "workbench" else ["boot", "source", "target", None]
    (game / "game.json").write_text(json.dumps({
        "id": case, "title": case, "configuration": "standard",
        "disks": [{"id": name, "filename": f"{name}.adf"} for name in ("boot", "source", "target")],
        "mounted": startup,
    }), encoding="utf-8")


def rgb(number):
    return tuple(number.to_bytes(3, "big"))


class GuestFrame:
    def __init__(self, path, *, width, height, field):
        self.width = width
        self.height = height
        self.field = field
        self.image = Image.frombytes("RGB", (width, height), path.read_bytes())
        self.pixels = self.image.load()

    def pixel(self, x, y):
        return self.pixels[x, y]

    def save(self, path):
        self.image.save(path)


class FloppySession:
    def __init__(self, window, case):
        self.window = window
        self.case = case
        self.directory = window.directory
        self.frame = None
        self.samples = tuple((dx, dy, rgb(color)) for dx, dy, color in POINTER_SAMPLES[case])

    def state(self):
        state = self.window.request("status")
        if state["error"]:
            raise RuntimeError(state["error"])
        return state

    def start(self):
        self.window.wait(screen="Library", game=self.case, idle=True)
        self.window.request("start_game")
        self.window.wait(screen="Session", active_game=self.case, running=True, idle=True)
        startup = ("boot", None, None, None) if self.case == "workbench" else ("boot", "source", "target", None)
        for drive, disk in enumerate(startup):
            state = self.state()["drives"][drive]
            if state["connected"] != (drive < 3) or state["inserted"] != (disk is not None):
                raise ValueError(f"DF{drive} has unexpected startup state {state}")
            if disk is not None:
                self.assert_mounted(drive, disk, protected=True)

    def assert_mounted(self, drive, name, *, protected):
        state = self.state()["drives"][drive]
        expected = self.directory / "library" / self.case / "disks" / f"{name}.adf"
        if (not state["connected"] or not state["inserted"] or not state["mounted"]
                or Path(state["mounted"]).resolve() != expected.resolve()
                or state["read_only"] != protected or (not protected and not state["write_access"])
                or state["write_failed"] or state["write_conflict"]):
            raise ValueError(f"DF{drive} has unexpected {name} state {state}")
        return state

    def wait_mounted(self, drive, name, *, protected):
        deadline = time.monotonic() + DRIVE_TIMEOUT
        while True:
            try:
                return self.assert_mounted(drive, name, protected=protected)
            except ValueError:
                if time.monotonic() >= deadline:
                    raise

    def mount(self, drive, name):
        self.release_pointer()
        original = self.state()
        if original["drives"][drive]["inserted"] or not original["drives"][drive]["connected"]:
            raise ValueError(f"DF{drive} must be connected and empty before mounting {name}")
        self.window.request("drive_control", drive=drive, read_only=False)
        self.window.click(f"{name}.adf", contains=True)
        self.wait_mounted(drive, name, protected=True)
        state = self.state()
        if not state["running"] or state["generation"] != original["generation"]:
            raise ValueError(f"Mounting DF{drive} stopped or reset the running guest")

    def unlock_target(self):
        self.release_pointer()
        self.window.request("drive_control", drive=2, read_only=True)
        self.wait_mounted(2, "target", protected=False)
        drives = self.state()["drives"]
        if any(state["inserted"] and not state["read_only"] for state in drives[:2]):
            raise ValueError("Clearing DF2 write protection unlocked a different disk")

    def verify_copy(self, *, protected):
        deadline = time.monotonic() + (0 if protected else 45)
        while True:
            self.assert_mounted(1, "source", protected=True)
            self.assert_mounted(2, "target", protected=protected)
            result = media(self.case, self.directory, "verify", protected=protected)
            self.assert_mounted(1, "source", protected=True)
            self.assert_mounted(2, "target", protected=protected)
            if result.returncode == 0:
                print(result.stdout, end="", flush=True)
                return
            if time.monotonic() >= deadline:
                raise ValueError(f"Mounted ADF comparison failed\n{result.stdout}{result.stderr}")
            time.sleep(0.5)

    def wait_frame(self, description, predicate, *, timeout=15):
        deadline = time.monotonic() + timeout
        previous = None
        while time.monotonic() < deadline:
            self.state()
            report = self.window.request("frame")
            if report is None or report["field"] == previous:
                continue
            self.frame = GuestFrame(self.directory / "frame.rgb", **report)
            previous = self.frame.field
            result = predicate(self.frame)
            if result:
                return result
        raise TimeoutError(f"Waiting for {description} at guest field {previous}")

    def capture_pointer(self):
        if self.state()["captured"]:
            return
        self.window.request("guest_button", pressed=True)
        self.window.request("guest_button", pressed=False)
        self.window.wait(captured=True)

    def release_pointer(self):
        if self.state()["captured"]:
            for pressed in (True, False):
                self.window.request("guest_button", pressed=pressed, middle=True)
            self.window.wait(captured=False)

    def pointer(self):
        def locate(frame):
            pixel = frame.pixel
            dx, dy, color = self.samples[-1]
            return next(((x, y) for y in range(0, frame.height - 16, 2)
                         for x in range(0, frame.width - 14, 2)
                         if pixel(x + dx, y + dy) == color
                         and all(pixel(x + ox, y + oy) == shade for ox, oy, shade in self.samples[:-1])), None)
        return self.wait_frame("visible guest pointer", locate)

    def move(self, x, y, tolerance=4):
        self.capture_pointer()
        for _ in range(16):
            current_x, current_y = self.pointer()
            dx, dy = x - current_x, y - current_y
            if abs(dx) <= tolerance and abs(dy) <= tolerance:
                return
            self.window.request("guest_move", dx=max(-60, min(dx // 2, 60)), dy=max(-60, min(dy // 2, 60)))
            origin = self.frame.field
            self.wait_frame("guest mouse motion", lambda frame: frame.field >= origin + 2)
        raise ValueError(f"Guest pointer did not reach ({x}, {y})")

    def click_guest(self, x, y, *, count=1, hold_fields=2, tolerance=4):
        self.move(x, y, tolerance)
        for _ in range(count):
            self.window.request("guest_button", pressed=True)
            origin = self.state()["field"]
            self.wait_frame("guest pointer button held", lambda frame: frame.field >= origin + hold_fields)
            self.window.request("guest_button", pressed=False)
            origin = self.state()["field"]
            self.wait_frame("guest pointer button released", lambda frame: frame.field >= origin + 2)
        return self.frame.field

    def tap(self, physical, *, shifted=False):
        if shifted:
            self.window.request("guest_key", physical="ShiftLeft", pressed=True)
        self.window.request("guest_key", physical=physical, pressed=True)
        self.window.request("guest_key", physical=physical, pressed=False)
        if shifted:
            self.window.request("guest_key", physical="ShiftLeft", pressed=False)

    def type_command(self, command):
        print(f"Typing AmigaDOS command {command!r}", flush=True)
        keys = {" ": "Space", ":": "Semicolon", ".": "Period", "/": "Slash"}
        for char in command:
            self.tap(keys[char] if char in keys else f"Key{char.upper()}", shifted=char == ":" or char.isupper())
        self.tap("Enter")


def play(executable, directory, case, phase, workflow):
    with native_window(executable, directory, case, log_name=f"{phase}.log") as window:
        guest = FloppySession(window, case)
        try:
            guest.start()
            workflow(guest)
        except Exception:
            if guest.frame is not None:
                guest.frame.save(directory / f"{phase}-failure.png")
            raise

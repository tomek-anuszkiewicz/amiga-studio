"""Copy files with native Workbench and read them after a fresh application launch."""

import argparse
from functools import cached_property, lru_cache
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from floppy_copy_media import SECTORS, SECTOR_BYTES
from native_floppy import play, prepare_library
from native_support import build_native, evidence_directory


COPY = "copy source: to target: all quiet"
TYPE = "type target:known.txt"
PAYLOAD = "DESKTOP-FLOPPY-PAYLOAD-20261126"
BITMAP_VALID = 0xFFFFFFFF


class Pattern:
    def __init__(self, firmware, text):
        self.width = len(text) * 8
        self.foreground = []
        self.background = []
        # The checked Kickstart 34.5 ROM contains eight Topaz glyph rows 192 bytes apart.
        for index, character in enumerate(text.encode("ascii")):
            for row in range(8):
                bits = firmware[0x9114 + 192 * row + character]
                for column in range(8):
                    points = self.foreground if bits & (0x80 >> column) else self.background
                    points.append((index * 8 + column, row * 2))

    def at(self, frame, x, y):
        if x + self.width > frame.width or y + 14 >= frame.height:
            return False
        foreground_x, foreground_y = self.foreground[0]
        background_x, background_y = self.background[0]
        pixel = frame.pixel
        foreground = pixel(x + foreground_x, y + foreground_y)
        background = pixel(x + background_x, y + background_y)
        return (foreground != background
                and all(pixel(x + dx, y + dy) == foreground for dx, dy in self.foreground)
                and all(pixel(x + dx, y + dy) == background for dx, dy in self.background))

    def matches(self, frame, start=0, stop=None, left=0):
        height = min(stop or frame.height, frame.height - 14)
        for y in range(start + start % 2, height, 2):
            for x in range(left, frame.width - self.width + 1):
                if self.at(frame, x, y):
                    yield x, y

    def find(self, frame, **bounds):
        return next(self.matches(frame, **bounds), None)


class Workbench:
    def __init__(self, guest):
        self.guest = guest
        self.firmware = (guest.directory / "kickstart.rom").read_bytes()

    @lru_cache(maxsize=256)
    def text(self, value):
        return Pattern(self.firmware, value)

    def find(self, frame, text, **bounds):
        return self.text(text).find(frame, **bounds)

    def icon(self, frame, name):
        # Workbench puts mounted volume captions along the right edge.
        return self.find(frame, name, start=60, left=frame.width // 2 + 1)

    @cached_property
    def prompt_starts(self):
        return tuple(self.text(f"{number}.") for number in range(1, 10))

    def prompt_after(self, frame, row):
        end = self.text(">")
        return any(end.at(frame, column, y)
                   for start in self.prompt_starts
                   for x, y in start.matches(frame, row + 1)
                   for column in range(x + 16, min(x + 336, frame.width - 8), 8))

    def wait_for_icon(self, stage, predicate, *, timeout=45, settled_fields=0):
        first_seen = None

        def observe(frame):
            nonlocal first_seen
            # The pointer may hide the left edge of the requester heading.
            requester = self.find(frame, "tem Request")
            if requester:
                for error in ("has a read/write error", "Error validating disk"):
                    detail = self.find(frame, error, start=requester[1] + 1)
                    if detail and (error != "Error validating disk" or
                                   self.find(frame, "Disk is unreadable", start=detail[1] + 1)):
                        raise ValueError(f"{stage}: Workbench showed a System Request for {error}")
            if not predicate(frame):
                first_seen = None
                return False
            if first_seen is None:
                first_seen = frame.field
            return frame.field >= first_seen + settled_fields

        self.guest.wait_frame(stage, observe, timeout=timeout)

    def boot(self):
        self.wait_for_icon("Workbench1.3 desktop", lambda frame:
                           self.find(frame, "free memory", stop=60) and self.icon(frame, "Workbench1.3"),
                           timeout=240)

    def mount(self, drive, name):
        self.guest.mount(drive, name.lower())
        self.wait_for_icon(f"{name} volume icon after inserting DF{drive}",
                           lambda frame: self.icon(frame, name), settled_fields=50)
        print(f"Workbench recognized the {name} disk at field {self.guest.frame.field}", flush=True)

    def open_shell(self):
        position = self.icon(self.guest.frame, "Workbench1.3")
        if position is None:
            raise ValueError("Missing Workbench1.3 icon after mounting data disks")
        self.guest.click_guest(position[0] + 45, position[1] - 18, count=2)
        x, y = self.guest.wait_frame("Shell icon in Workbench disk window",
                                     lambda frame: self.find(frame, "Shell"), timeout=45)
        self.guest.click_guest(x + 18, y - 14, count=2)
        self.guest.move(480, 420)

        def shell_prompt(frame):
            heading = self.find(frame, "AmigaShell")
            return heading and self.prompt_after(frame, heading[1])

        self.guest.wait_frame("AmigaShell window and prompt", shell_prompt, timeout=45)

    def returned(self, frame, attempts):
        echoes = list(self.text(COPY).matches(frame))
        return len(echoes) >= attempts and self.prompt_after(frame, echoes[-1][1])

    def protected_copy(self):
        operation = self.guest.start_copy("protected COPY", protected=True)
        self.guest.type_command(COPY)

        def rejected(frame):
            for error in ("write protected", "write-protected", "Write Protected"):
                match = self.find(frame, error)
                if match is not None:
                    for button in ("Cancel", "CANCEL"):
                        cancel = self.find(frame, button, start=match[1] + 1)
                        if cancel is not None:
                            return cancel
            return None

        x, y = self.guest.wait_frame("write-protection requester and Cancel", rejected,
                                     timeout=45, after_field=operation.start["field"])
        self.guest.frame.save(self.guest.directory / "workbench-write-protected.png")
        self.guest.click_guest(x + 20, y + 7)
        self.guest.move(480, 420)
        self.guest.wait_frame("Shell prompt after protected COPY", lambda frame: self.returned(frame, 1),
                              timeout=45, after_field=self.guest.frame.field)
        self.guest.verify_copy(operation)

    def writable_copy(self):
        from amitools.fs.FileName import FileName
        from amitools.fs.FSString import FSString

        payload = self.guest.directory / "expected" / "payload.bin"
        payload_size = payload.stat().st_size
        root = (SECTORS // 2) * SECTOR_BYTES
        # OFS RootBlock starts its hash table at longword 6 and puts its bitmap
        # flag 50 longwords from the end.
        bitmap = root + SECTOR_BYTES - 50 * 4
        entry = root + (6 + FileName(FSString(payload.name)).hash()) * 4

        def copy_published(report):
            bitmap_flag, header_block = report["media_words"]
            if bitmap_flag != BITMAP_VALID or not header_block or header_block >= SECTORS:
                return None
            # OFS FileHeaderBlock stores the byte size 47 longwords from the end.
            size = (header_block + 1) * SECTOR_BYTES - 47 * 4
            header = self.guest.disk_settlement((bitmap, size))
            if (header is None or header["pending"]
                    or header["media_words"] != [BITMAP_VALID, payload_size]
                    or any(header[key] != report[key] for key in ("generation", "mount_id", "recordings"))):
                return None
            return {**header, "root_field": report["field"], "root_cck": report["cck"],
                    "bitmap_valid": True, "payload_header_block": header_block, "payload_bytes": payload_size}

        self.guest.unlock_target()
        self.guest.capture_pointer()
        operation = self.guest.start_copy("writable COPY", protected=False, media_word_offsets=(bitmap, entry))
        if operation.start["media_words"] != [BITMAP_VALID, 0]:
            raise ValueError(f"Expected a valid OFS bitmap and no payload on the target: {operation.start}")
        self.guest.type_command(COPY)

        def copied(frame):
            requester = self.find(frame, "System Request")
            if requester:
                for x, y in self.text("Target").matches(frame, requester[1] + 21):
                    if self.text("Volume").at(frame, x, y - 20) and self.text("is write protected").at(frame, x, y + 20):
                        raise ValueError("Workbench rejected the writable COPY: Volume Target is write protected")
            return self.returned(frame, 2)

        self.guest.wait_frame("Shell prompt after writable COPY", copied,
                              timeout=300, after_field=operation.start["field"])
        self.guest.frame.save(self.guest.directory / "workbench-copy-return.png")
        self.guest.verify_copy(operation, media_word_offsets=(bitmap, entry), confirm=copy_published)

    def readback(self):
        self.guest.type_command(TYPE)

        def payload(frame):
            command = self.find(frame, TYPE)
            if command is None:
                return False
            text = self.find(frame, PAYLOAD, start=command[1] + 1)
            return text and self.prompt_after(frame, text[1])

        self.guest.wait_frame("TYPE output and following Shell prompt", payload, timeout=45)
        self.guest.frame.save(self.guest.directory / "workbench-cold-boot-type.png")
        print("Fresh Workbench session read the copied text from Target", flush=True)


def copy(guest):
    workbench = Workbench(guest)
    workbench.boot()
    workbench.mount(1, "Source")
    workbench.mount(2, "Target")
    workbench.open_shell()
    workbench.protected_copy()
    workbench.writable_copy()


def cold_boot(guest):
    workbench = Workbench(guest)
    workbench.boot()
    workbench.mount(2, "Target")
    workbench.open_shell()
    workbench.readback()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--executable", type=Path, help="Use an existing native-app-tests build")
    args = parser.parse_args()
    if sys.platform != "win32":
        parser.error("APP-01 requires Windows")
    directory = evidence_directory("workbench")
    try:
        prepare_library("workbench", directory)
        executable = args.executable.resolve() if args.executable else build_native()
        play(executable, directory, "workbench", "copy", copy)
        play(executable, directory, "workbench", "cold-boot", cold_boot)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"APP-01: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

"""Verify native X-Copy DOSCOPY with Verify and both mounted ADF files."""

import argparse
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from native_floppy import play, prepare_library, rgb
from native_support import build_native, evidence_directory


# X-Copy draws each eight-pixel-wide character at twice its native size.
# Each hexadecimal byte represents one row of the named text, from top to bottom.
DOSCOPY = (0xf86c6666666cf8, 0x386cc6c6c66c38, 0x3c6670380e663c, 0x3c66c0c0c0663c, 0x386cc6c6c66c38, 0xfc66667c6060f0, 0xc3c3663c18183c)
CYLINDER_00 = (0x78ccdcfceccc78, 0x78ccdcfceccc78)
CYLINDER_79 = (0xfccc0c18303030, 0x78cccc7c0c1870)
BOTH = (0xfc66667c6666fc, 0x386cc6c6c66c38, 0x7e5a181818183c, 0x6666667e666666)
OPERATION_COMPLETE = (0x386cc6c6c66c3800, 0x0000dc66667c60f0, 0x00003c667e603c00, 0x0000ec766660f000, 0x00003c061e663b00, 0x08183e18181a0c00, 0x1800381818183c00, 0x00003c6666663c00, 0x00007c6666666600, 0, 0x00003c6660663c00, 0x00003c6666663c00, 0x000066776b636300, 0x0000dc66667c60f0, 0x3818181818183c00, 0x00003c667e603c00, 0x08183e18181a0c00, 0x00003c667e603c00, 0, 0x183c3c1818001800, 0x183c3c1818001800)
BLACK = rgb(0)
CONTROL_GREEN = rgb(0x229922)
STATUS_GREEN = rgb(0x33FF33)


def pixels_match(frame, samples):
    return all(frame.pixel(x, y) == rgb(color) for x, y, color in samples)


def text_at(frame, x, y, height, ink, glyphs):
    return all(frame.pixel(x + 16 * index + 2 * column, y + 2 * row)
               == (ink if glyph & (0x80 >> column) << (8 * (height - row - 1)) else BLACK)
               for index, glyph in enumerate(glyphs)
               for row in range(height) for column in range(8))


def title(frame):
    return (frame.width, frame.height) == (720, 568) and pixels_match(frame, (
        (200, 50, 0x888888), (520, 56, 0x999999), (506, 380, 0x336633),
    ))


def doscopy_settings(frame):
    return title(frame) and all(text_at(frame, x, 160, 7, CONTROL_GREEN, glyphs)
                                for x, glyphs in ((288, CYLINDER_00), (374, CYLINDER_79),
                                                  (446, BOTH), (112, DOSCOPY), (224, (0,))))


def copy_drives(frame, target):
    return doscopy_settings(frame) and pixels_match(frame, (
        (161, 236, 0xFFFF00), (99, 236, 0xDDDDDD), (223, 236, 0xDDDDDD),
        (99, 336, 0x999999), (161, 336, 0x999999), (222, 338, target),
    ))


def verify_selected(frame):
    return copy_drives(frame, 0xEE2200) and pixels_match(frame, (
        (221, 331, 0xFFFFFF), (221, 333, 0xFFFFFF), (223, 335, 0xFFFF00),
    ))


def operation_complete(frame):
    return title(frame) and text_at(frame, 74, 404, 8, STATUS_GREEN, OPERATION_COMPLETE)


def check_copy(guest):
    guest.wait_frame("X-Copy release 1.2 with DOSCOPY, both sides and cylinders 00–79",
                     doscopy_settings, timeout=90)
    guest.unlock_target()
    released = guest.click_guest(158, 232, hold_fields=3, tolerance=2)
    guest.move(280, 375)
    guest.wait_frame("DF1 source and cleared target lamps", lambda frame:
                     frame.field >= released + 12 and copy_drives(frame, 0x999999))
    guest.click_guest(218, 328, hold_fields=3, tolerance=2)
    guest.move(280, 375)
    guest.wait_frame("amber DF2 target lamp", lambda frame: copy_drives(frame, 0xEE9900))
    guest.click_guest(218, 328, hold_fields=3, tolerance=2)
    guest.move(280, 375)
    guest.wait_frame("DF1 source and DF2 target with Verify", verify_selected)
    guest.frame.save(guest.directory / "xcopy-verify-selected.png")
    print("Observed DOSCOPY Verify selected before GO", flush=True)
    if operation_complete(guest.frame):
        raise ValueError("X-Copy displayed completion before GO")
    operation = guest.start_copy("DOSCOPY with Verify", protected=False)
    guest.click_guest(84, 142, hold_fields=3, tolerance=2)
    guest.wait_frame("Operation complete !!", operation_complete, timeout=420,
                     after_field=operation.start["field"])
    guest.frame.save(guest.directory / "xcopy-operation-complete.png")
    print("Observed Operation complete !!", flush=True)
    guest.verify_copy(operation)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--executable", type=Path, help="Use an existing native-app-tests build")
    args = parser.parse_args()
    if sys.platform != "win32":
        parser.error("APP-02 requires Windows")
    directory = evidence_directory("xcopy")
    try:
        prepare_library("xcopy-ndos", directory)
        executable = args.executable.resolve() if args.executable else build_native()
        play(executable, directory, "xcopy-ndos", "copy", check_copy)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"APP-02: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

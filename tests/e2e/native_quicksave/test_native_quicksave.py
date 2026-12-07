"""Verify native Quick Save and Quick Load from a visible Library or diagnostic session."""

import argparse
import json
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from native_support import build_native, evidence_directory, native_window


INITIAL_REGISTER = 0x12345678
SAVED_REGISTER = 0x89ABCDEF
LATER_REGISTER = 0x76543210
SAVED_BYTE = 0xBE
LATER_BYTE = 0x42
GAME = "Register persistence"


def prepare(directory, launch):
    library = directory / "library"
    library.mkdir()
    rom = bytearray(262144)
    rom[:8] = bytes.fromhex("0007000000fc0100")
    # Set COLOR00 before entering a loop that leaves the tested RAM and registers alone.
    rom[0x100:0x10A] = bytes.fromhex("33fc01a300dff18060fe")
    (library / "kick.rom").write_bytes(rom)
    if launch == "library":
        game = library / "register-persistence"
        disks = game / "disks"
        disks.mkdir(parents=True)
        (disks / "Disk 1.adf").write_bytes(bytes((0x11,)) * 901120)
        (game / "game.json").write_text(json.dumps({
            "id": "register-persistence", "title": GAME, "configuration": "standard",
            "disks": [{"id": "disk-one", "filename": "Disk 1.adf"}],
            "mounted": ["disk-one", None, None, None],
        }), encoding="utf-8")


def paused_fixture(window, register, byte):
    window.wait(running=False, idle=True)
    actual = window.request("observe_fixture")
    expected = {"register": register, "byte": byte}
    if actual != expected:
        raise ValueError(f"Expected paused state {expected}, observed {actual}")


def check_quicksave(window, launch):
    if launch == "library":
        window.wait(screen="Library", game="register-persistence", idle=True)
        window.request("start_game")
    active_game = "register-persistence" if launch == "library" else None
    window.wait(screen="Session", view="ScreenOnly", active_game=active_game, running=True, idle=True)
    window.click("Pause")
    window.wait(running=False, idle=True)
    window.request("studio")
    window.wait(view="Developer", idle=True)
    window.request("edit_fixture", register=INITIAL_REGISTER, byte=SAVED_BYTE)
    paused_fixture(window, INITIAL_REGISTER, SAVED_BYTE)
    window.click(f"{INITIAL_REGISTER:08X}", contains=True)
    window.wait(draft=f"{INITIAL_REGISTER:08X}", draft_focused=True, idle=True)
    window.request("register_draft", text=f"{SAVED_REGISTER:08X}")
    window.wait(draft=f"{SAVED_REGISTER:08X}", idle=True)
    paused_fixture(window, INITIAL_REGISTER, SAVED_BYTE)
    window.click("Game View", contains=True)
    window.wait(view="ScreenOnly", running=False, draft=None, idle=True)
    paused_fixture(window, SAVED_REGISTER, SAVED_BYTE)
    print("Game View applied the pending register value", flush=True)

    window.click("Quick save")
    state = window.wait(quicksave=True, idle=True)
    window.request("studio")
    window.wait(view="Developer", idle=True)
    window.request("edit_fixture", register=LATER_REGISTER, byte=LATER_BYTE)
    paused_fixture(window, LATER_REGISTER, LATER_BYTE)
    window.click("Game View", contains=True)
    window.wait(view="ScreenOnly", running=False, idle=True)
    window.click("Quick load")
    running = launch == "diagnostic"
    window.wait(view="ScreenOnly", running=running, generation=state["generation"] + 1, idle=True)
    if running:
        window.click("Pause")
        window.wait(running=False, idle=True)
    paused_fixture(window, SAVED_REGISTER, SAVED_BYTE)
    print("Quick Load restored the saved RAM byte and CPU register", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--launch", choices=("library", "diagnostic"), required=True)
    parser.add_argument("--executable", type=Path, help="Use an existing native-app-tests build")
    args = parser.parse_args()
    directory = evidence_directory(f"native-{args.launch}-quicksave")
    try:
        prepare(directory, args.launch)
        executable = args.executable.resolve() if args.executable else build_native()
        with native_window(executable, directory, args.launch) as window:
            check_quicksave(window, args.launch)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"native-{args.launch}-quicksave: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

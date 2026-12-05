"""Launch the native Game runner with the selected floppy workload."""

from ...execution import native_game


def measure(executable, disposable, rom, workload):
    return native_game(
        str(executable), disposable.parent / "game", rom, adf=disposable,
        extra_env={"AMIGA_FLOPPY_FPS": workload},
    )

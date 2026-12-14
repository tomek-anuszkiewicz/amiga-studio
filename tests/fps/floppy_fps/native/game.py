"""Launch the native Game runner with the selected floppy workload."""

from ...execution import native_game


def measure(executable, disposable, rom, workload, *, environment=None):
    return native_game(
        str(executable), disposable.parent / "game", rom, adf=disposable,
        extra_env={"AMIGA_GAME_FPS_PEAK": "1", "AMIGA_FLOPPY_FPS": workload},
        environment=environment,
    )

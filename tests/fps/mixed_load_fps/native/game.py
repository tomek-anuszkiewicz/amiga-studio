"""Launch native Mixed Load FPS Game through its temporary Library."""

from ...execution import native_game


def measure(executable, directory, rom, adf):
    return native_game(str(executable), directory, rom, adf=adf, extra_env={"AMIGA_GAME_FPS_PEAK": "1"})

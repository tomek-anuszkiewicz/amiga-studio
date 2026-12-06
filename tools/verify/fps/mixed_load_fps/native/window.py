"""Build and launch native Mixed Load FPS Game sessions with a private ROM copy."""

from pathlib import Path

from kickstart_fixture import KICKSTART_PATH

from ... import execution

MAX_LAUNCHES = 6


def measure(row, directory, settings, adf, series, record_attempt, *, artifacts=None):
    rom = directory / KICKSTART_PATH.name
    rom.write_bytes(settings.kickstart_bytes)
    executable = (execution.build_game() if artifacts is None
                  else artifacts.get("desktop-game", execution.build_game))
    row["artifact_sha256"] = execution.sha256(Path(executable))
    row["boot_rom_sha256"] = execution.sha256(rom)
    row["compatibility"]["build"]["features"] = [execution.GAME_FEATURE]
    attempts = row["attempts"] = []
    for number in range(1, MAX_LAUNCHES + 1):
        attempt = {"launch": number}
        attempts.append(attempt)
        row["launch_count"] = number
        try:
            report = execution.native_game(executable, directory / f"game-{number}", rom, adf=adf)
            record_attempt(attempt, report)
        except Exception as error:
            attempt.update(outcome="failed", error=f"{type(error).__name__}: {error}")
            attempt.setdefault("stage", "unknown")
            raise
        if len(row.get("samples", [])) == series:
            return
    raise ValueError(f"Collected {len(row.get('samples', []))} of {series} valid samples "
                     f"after {MAX_LAUNCHES} native Game launches")

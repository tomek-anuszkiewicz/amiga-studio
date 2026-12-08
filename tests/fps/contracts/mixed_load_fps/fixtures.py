"""Synthetic launch inputs for Mixed Load FPS contracts."""

from kickstarts.rom_checksum_fixture import MATCHING_ROM, ROM_PATH, write_manifest

from contracts.fixtures import mixed_game


def game_run(rate=100):
    return mixed_game(rate)


def supply_rom(root):
    write_manifest(root)
    path = root / ROM_PATH
    path.write_bytes(MATCHING_ROM)
    return path.resolve()

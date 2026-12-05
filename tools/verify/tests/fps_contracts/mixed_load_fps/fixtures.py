"""Synthetic launch inputs for Mixed Load FPS contracts."""

from kickstart_fixtures import MATCHING_ROM, ROM_PATH, write_manifest


def game_run(count=120, seconds=10.5):
    return {
        "generation": 2,
        "sample": {"warmup_start_field": 968, "start_field": 1000,
                   "end_field": 1000 + count, "seconds": seconds, "speed": 4.0},
        "boot_first": {"cck": 100, "field_number": 960, "fields": 1, "work_loops": 10, "fault": 0},
        "guest_before": {"cck": 150, "field_number": 968, "fields": 2, "work_loops": 20, "fault": 0},
        "guest_after": {"cck": 500, "field_number": 1010 + count,
                        "fields": 4, "work_loops": 40, "fault": 0},
        "renderer": "fixture renderer",
        "display": {"pixels_per_point": 1.0, "screen_scale": "Fit"},
    }


def supply_rom(root):
    write_manifest(root)
    path = root / ROM_PATH
    path.write_bytes(MATCHING_ROM)
    return path.resolve()

"""Build the Disk Patrol ROM and write its Library checksum."""

from hashlib import sha256
import json
from pathlib import Path


SOURCE = Path(__file__).resolve().parent
LIBRARY = SOURCE.parents[1] / "library"
ROM_REFERENCE = "kickstarts/Disk Patrol.rom"


def main():
    program = (SOURCE / "disk_patrol.bin").read_bytes()
    rom = bytearray(256 * 1024)
    if len(program) > len(rom) - 0x100:
        raise ValueError("The Disk Patrol guest program does not fit its ROM.")
    rom[:4] = (0x0007_F000).to_bytes(4, "big")
    rom[4:8] = (0x00FC_0100).to_bytes(4, "big")
    rom[0x100:0x100 + len(program)] = program
    (LIBRARY / ROM_REFERENCE).write_bytes(rom)
    inventory = {"entries": [{
        "reference": ROM_REFERENCE,
        "recognition": "custom",
        "support": "unverified",
        "sha256": sha256(rom).hexdigest(),
    }]}
    (LIBRARY / "kickstarts.json").write_text(
        json.dumps(inventory, indent=2) + "\n", encoding="utf-8", newline="\n"
    )


if __name__ == "__main__":
    main()

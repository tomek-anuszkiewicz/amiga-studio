"""Build the Disk Patrol ADF with the demo board in sector zero."""

from pathlib import Path


LIBRARY = Path(__file__).resolve().parents[2] / "library"


def main():
    board = bytes(
        (x + 2 * y + x // 4 + y // 3 + 1) % 4 for y in range(10) for x in range(16)
    )
    disk = board.ljust(880 * 1024, b"\0")
    (LIBRARY / "Disk Patrol/disks/Disk Patrol Board.adf").write_bytes(disk)


if __name__ == "__main__":
    main()

"""Assemble the five floppy FPS workloads and package two bootable 880 KiB ADFs."""

import argparse
from itertools import groupby
from pathlib import Path
import struct
import subprocess
import tempfile

SCENE = Path(__file__).resolve().parent
PROGRAMS = ("read", "write", "inserted_stopped", "inserted_spinning", "ejected_spinning")
BOOT_BYTES = 1024
PAYLOAD_OFFSET = 0x500
PAYLOAD_BYTES = 0x1F00
SECTOR_BYTES = 512
ADF_BYTES = 80 * 2 * 11 * SECTOR_BYTES
FIRST_SECTOR = 11 + 7
SECOND_SECTOR = 11 + 8
SCRATCH_SECTOR = 11 + 10
SCRATCH_INITIAL = 0x3C


def sector_pattern(seed):
    return bytes((index & 255) ^ seed for index in range(SECTOR_BYTES))


def put_sector(image, number, data):
    offset = number * SECTOR_BYTES
    if len(data) != SECTOR_BYTES or offset < PAYLOAD_OFFSET + PAYLOAD_BYTES:
        raise ValueError("Sector overlaps the boot payload or has the wrong length")
    image[offset : offset + SECTOR_BYTES] = data


def boot_checksum(block):
    mask = 0xFFFFFFFF
    total = 0
    for (word,) in struct.iter_unpack(">I", block):
        total += word
        total = (total & mask) + (total >> 32)
    return mask ^ total


def disk_image(boot, payload, first, second):
    if len(boot) != PAYLOAD_OFFSET or boot[:8] != b"DOS\0\0\0\0\0":
        raise ValueError("Unexpected boot block or continuation layout")
    if len(payload) > PAYLOAD_BYTES:
        raise ValueError(f"{len(payload)}-byte program exceeds the {PAYLOAD_BYTES}-byte slot")
    image = bytearray(ADF_BYTES)
    image[:PAYLOAD_OFFSET] = boot
    image[PAYLOAD_OFFSET : PAYLOAD_OFFSET + len(payload)] = payload
    struct.pack_into(">I", image, 4, boot_checksum(image[:BOOT_BYTES]))
    put_sector(image, FIRST_SECTOR, first)
    put_sector(image, SECOND_SECTOR, second)
    put_sector(image, SCRATCH_SECTOR, bytes([SCRATCH_INITIAL]) * SECTOR_BYTES)
    return image


# Five-by-seven lettering uses one byte per row. Only the title's letters are needed.
GLYPHS = {
    "D": (30, 17, 17, 17, 17, 17, 30),
    "E": (31, 16, 16, 30, 16, 16, 31),
    "F": (31, 16, 16, 30, 16, 16, 16),
    "I": (31, 4, 4, 4, 4, 4, 31),
    "K": (17, 18, 20, 24, 20, 18, 17),
    "L": (16, 16, 16, 16, 16, 16, 31),
    "O": (14, 17, 17, 17, 17, 17, 14),
    "P": (30, 17, 17, 30, 16, 16, 16),
    "S": (15, 16, 16, 14, 1, 1, 30),
    "Y": (17, 17, 10, 4, 4, 4, 4),
}


def picture():
    width, height = 320, 256
    pixels = bytearray(width * height)

    def stripe(y, left, right, color):
        pixels[y * width + left : y * width + right] = bytes([color]) * (right - left)

    def rectangle(x, y, w, h, color):
        for row in range(y, y + h):
            stripe(row, x, x + w, color)

    for y in range(height):
        stripe(y, 0, width, (0, 1, 0, 4)[y // 64])
    for n in range(38):
        x, y = 9 + (n * 53 % 300), 11 + (n * 67 % 232)
        rectangle(x, y, 2 if n % 3 == 0 else 1, 1, 5 if n % 4 == 0 else 3)

    # Wings, fuselage, cockpit, engine and exhaust, centered at x=160.
    for y in range(94, 143):
        radius = 13 + (y - 94) * 5 // 4
        stripe(y, 160 - radius, 160 + radius, 7)
        stripe(y, 164 - radius, 156 + radius, 6 if y < 130 else 10)
    for y in range(62, 148):
        radius = min(23, 1 + (y - 62) * 2 // 7)
        stripe(y, 160 - radius, 160 + radius, 3)
        stripe(y, 163 - radius, 160 + radius, 8)
    for y in range(83, 106):
        radius = 4 + min(y - 83, 105 - y) // 2
        stripe(y, 160 - radius, 160 + radius, 14)
        stripe(y, 160, 160 + radius, 9)
    rectangle(148, 143, 24, 5, 7)
    for y in range(148, 172):
        radius = 10 - (y - 148) // 3
        stripe(y, 160 - radius, 160 + radius, 11)
        stripe(y, 163 - radius, 157 + radius, 12 if y >= 156 else 13)

    rectangle(38, 187, 244, 43, 7)
    rectangle(40, 189, 240, 39, 2)
    rectangle(43, 192, 234, 33, 14)
    for index, letter in enumerate("FLOPPY DISK"):
        if letter == " ":
            continue
        for row, bits in enumerate(GLYPHS[letter]):
            for column in range(5):
                if bits & (1 << (4 - column)):
                    rectangle(62 + 18 * index + 3 * column, 198 + 3 * row, 3, 3, 9)

    planes = bytearray()
    for plane in range(4):
        for start in range(0, len(pixels), 8):
            word = 0
            for color in pixels[start : start + 8]:
                word = (word << 1) | ((color >> plane) & 1)
            planes.append(word)
    delta = (byte if index < 40 else byte ^ planes[index - 40]
             for index, byte in enumerate(planes))
    packed = bytearray()
    literals = bytearray()

    def flush_literals():
        for start in range(0, len(literals), 127):
            chunk = literals[start : start + 127]
            packed.append(0x80 | len(chunk))
            packed.extend(chunk)
        literals.clear()

    for byte, run in groupby(delta):
        count = sum(1 for _ in run)
        if count < 3:
            literals.extend([byte] * count)
            continue
        flush_literals()
        while count:
            chunk = min(count, 127)
            packed.extend((chunk, byte))
            count -= chunk
    flush_literals()
    packed.append(0)
    return packed


def build(assembler, output_directory):
    output_directory.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as temporary:
        inputs = Path(temporary)
        first = sector_pattern(0x31)
        second = bytes((255 - (index & 255)) ^ 0xA7 for index in range(SECTOR_BYTES))
        (inputs / "first.sector").write_bytes(first)
        (inputs / "second.sector").write_bytes(second)
        (inputs / "write.sector").write_bytes(sector_pattern(0xA5))
        (inputs / "picture.rle").write_bytes(picture())

        def assemble(name, origin):
            binary = inputs / f"{name}.bin"
            subprocess.run(
                [assembler, SCENE / f"{name}.as", "-I", SCENE, "-I", inputs,
                 "--origin", hex(origin), "--Werror", "-o", binary],
                check=True,
            )
            return binary.read_bytes()

        boot = assemble("boot", 0)
        programs = {name: assemble(name, 0x1000) for name in PROGRAMS}
        for name in ("read", "write"):
            (output_directory / f"{name}.adf").write_bytes(
                disk_image(boot, programs[name], first, second)
            )
        for name, program in programs.items():
            (output_directory / f"{name}.bin").write_bytes(program)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--assembler", type=lambda path: Path(path).resolve(), required=True)
    parser.add_argument("--output-directory", type=Path, default=SCENE)
    args = parser.parse_args()
    build(args.assembler, args.output_directory)


if __name__ == "__main__":
    main()

"""Inputs and guest program for the short Extended ADF recording."""

from io import BytesIO
from struct import iter_unpack, pack


PAL_REVOLUTION_CCK = 709_379
GUEST_BUDGET_CCK = 3 * PAL_REVOLUTION_CCK
TRACK_CELLS = 100_000
WRITE_CELL_CCK = 7
WRITTEN_CELLS = 101_339
FIRST_WRITTEN_CELL_BOUNDARY_CCK = 10
WRITE_WORDS = 8
READ_WORDS = 24
TIMING_ADDRESS = 0x3000
READ_ADDRESS = 0x5000

READY = 0x19
TRIGGERED = 0x37
COMPLETED = 0x2A
MISMATCH = 0x7F
PHASES = {
    TRIGGERED: "triggered",
    0x38: "write_armed",
    0x39: "write_complete",
    0x3A: "read_armed",
    0x3B: "read_complete",
    COMPLETED: "matched",
    MISMATCH: "mismatch",
}

# After INDEX, a sync word and a distinct left marker precede the write
# region. Blank cells on both sides of the target keep the write gate away
# from either marker even when its alignment shifts by a few cells.
TARGET = bytes.fromhex("a449 5255 494a 9555")
PREAMBLE_AND_SYNC = bytes.fromhex("aaaa aaaa 4489")
PREFIX = PREAMBLE_AND_SYNC + bytes.fromhex("5294 a949 2955") + bytes(8)
SUFFIX = bytes(9) + bytes.fromhex("9254 a949 2925 4a55 9254 52a9 2a4a 9529 54a9 4925 5295 2a49")
ORIGINAL_TRACK = (PREFIX + TARGET + SUFFIX).ljust(TRACK_CELLS // 8, b"\xaa")
# The first write retains the old bits on the local grid and extends the
# trailing MFM zeroes. The last three cells are 101 and the unused bits are zero.
WRITTEN_TRACK = (PREFIX + bytes(len(TARGET)) + SUFFIX).ljust(WRITTEN_CELLS // 8, b"\xaa") + bytes([0xA0])

# Paula samples on its seven-CCK separator clock and resets the phase at
# each transition. Stepping that clock over the authored cells (one turn
# per 709,379 CCKs) gives the following 24 words after sync. Long gaps
# can yield extra zero samples on this uniform raw grid.
PROTECTED_READ = bytes.fromhex(
    "5294 a949 2955 0000 0000 0000 0000 5224 a92a a4a5 4aaa 8000 "
    "0000 0000 0000 0024 952a 524a 4952 9564 9514 aa4a 92a5 4a55"
)
# The accepted write puts the bits on Paula's seven-CCK clock. The read
# after sync follows the authored pattern through the erasure and right marker.
WRITABLE_READ = WRITTEN_TRACK[len(PREAMBLE_AND_SYNC):len(PREAMBLE_AND_SYNC) + 2 * READ_WORDS]


def image(track, *, cells=TRACK_CELLS):
    return b"UAE-1ADF" + pack(">HHHHII", 0, 1, 0, 1, len(track), cells) + track


def transition_cells(track, cells):
    return (index for index in range(cells) if track[index // 8] & (0x80 >> (index % 8)))


def original_pulses():
    pulses = (
        (((index + 1) * PAL_REVOLUTION_CCK + TRACK_CELLS - 1) // TRACK_CELLS)
        % PAL_REVOLUTION_CCK
        for index in transition_cells(ORIGINAL_TRACK, TRACK_CELLS)
    )
    return sorted(pulses)


def recorded_pulses():
    return [FIRST_WRITTEN_CELL_BOUNDARY_CCK + index * WRITE_CELL_CCK
            for index in transition_cells(WRITTEN_TRACK, WRITTEN_CELLS)]


def recorded_image():
    # Each pulse on the local grid is within three CCKs of the same cell's
    # trailing boundary on the uniform raw grid, so projection retains its bit.
    return image(WRITTEN_TRACK, cells=WRITTEN_CELLS)


def guest_clocks(ram):
    """Return each guest milestone on the CIA-A timer's CCK scale."""
    events = ("trigger", "write_armed", "write_complete", "read_armed", "read_complete", "result")
    clocks = {}
    for index, event in enumerate(events):
        start = TIMING_ADDRESS + 8 * index
        cascade_before, high_before, low, high_after, cascade_after = ram[start:start + 5]
        if not any(ram[start:start + 5]):
            continue
        assert (high_before - high_after) % 256 <= 1
        assert (cascade_before - cascade_after) % 256 <= 1
        # Both higher bytes bracket the low-byte read. A changed higher
        # byte has wrapped to the second sample if the lower byte is high.
        high = high_after if low >= 128 else high_before
        cascade = cascade_after if high >= 128 else cascade_before
        clocks[event] = (0xFFFFFF - ((cascade << 16) | (high << 8) | low)) * 5
    return clocks


def recording_rom():
    rom = bytearray(256 * 1024)
    rom[:8] = pack(">II", 0x7F000, 0xFC0100)
    program = BytesIO()
    mismatch_branches = []

    def op(*words):
        program.write(pack(">" + "H" * len(words), *words))

    def immediate(opcode, value, address):
        program.write(pack(">HHI", opcode, value, address))

    def custom(register, value):
        immediate(0x33FC, value, 0xDFF000 + register)

    def wait_bit(address, bit, branch):
        immediate(0x0839, bit, address)
        op(branch | 0xF6)

    def wait_index():
        wait_bit(0xBFDD00, 4, 0x6700)  # CIA-B FLAG on the INDEX edge.

    def arm(length):
        custom(0x024, length)
        custom(0x024, length)

    def wait_dma():
        # MOVE.W INTREQR,D7; BTST #1,D7; BEQ.S back to MOVE.
        op(0x3E39, 0x00DF, 0xF01E, 0x0807, 0x0001, 0x67F4)

    def mark(index, phase):
        # Timer B counts underflows of Timer A. Sample both high bytes
        # on either side of the low byte, then publish the milestone in D2.
        for offset, register in enumerate((6, 5, 4, 5, 6)):
            address = TIMING_ADDRESS + 8 * index + offset
            program.write(pack(">HII", 0x13F9, 0xBFE001 + (register << 8), address))
        op(0x7400 | phase)

    def branch_word(condition):
        op(condition)
        offset = program.tell()
        op(0)
        return offset

    def fix_branch(offset):
        end = program.tell()
        program.seek(offset)
        op((end - offset) & 0xFFFF)
        program.seek(end)

    def compare(expected):
        for index, (word,) in enumerate(iter_unpack(">H", expected)):
            immediate(0x0C79, word, READ_ADDRESS + index * 2)
            mismatch_branches.append(branch_word(0x6600))

    op(0x46FC, 0x2700)  # Mask interrupts while polling.
    immediate(0x13FC, 0xFE, 0xBFE001)  # Release the ROM overlay.
    immediate(0x13FC, 0x01, 0xBFE201)
    immediate(0x13FC, 0xFF, 0xBFD100)
    immediate(0x13FC, 0xFF, 0xBFD300)
    immediate(0x13FC, 0x7F, 0xBFD100)  # Enable motor before selecting DF0.
    immediate(0x13FC, 0x77, 0xBFD100)  # Lower head, no step.
    custom(0x180, 0x0333)  # Gray until the comparison.
    custom(0x024, 0)
    custom(0x09C, 0x1002)  # Clear DSKBLK and DSKSYNC requests.
    custom(0x020, 0)
    custom(0x022, 0x2000)
    custom(0x07E, 0x4489)
    custom(0x09E, 0x8500)  # Fast disk clock and word sync.
    custom(0x096, 0x8210)  # Disk DMA and DMA master.
    for index in range(WRITE_WORDS):
        immediate(0x33FC, 0, 0x2000 + 2 * index)
    for index in range(READ_WORDS + 1):
        immediate(0x33FC, 0xDEAD, READ_ADDRESS + 2 * index)
    for register in (4, 5, 6, 7):
        immediate(0x13FC, 0xFF, 0xBFE001 + (register << 8))
    immediate(0x13FC, 0x41, 0xBFEF01)
    immediate(0x13FC, 0x01, 0xBFEE01)
    wait_bit(0xBFE001, 5, 0x6600)  # READY is active low.
    op(0x7400 | READY)
    wait_bit(0xBFE001, 7, 0x6600)  # Port 2 joystick fire is active low.
    mark(0, TRIGGERED)
    op(0x7200, 0x1239, 0x00BF, 0xE001)  # CIA-A status in D1.
    op(0x1639, 0x00BF, 0xDD00)  # Clear any stale INDEX.
    wait_index()
    op(0x363C, 139, 0x51CB, 0xFFFE)  # 140 DBRA iterations from INDEX.
    arm(0xC000 | WRITE_WORDS)
    mark(1, 0x38)
    wait_dma()
    mark(2, 0x39)
    # DSKBLK can precede the end of the write FIFO. Move its DMA pointer,
    # then leave DSKLEN untouched until the next INDEX so it can drain.
    custom(0x022, READ_ADDRESS)
    custom(0x09C, 0x1002)
    wait_index()
    custom(0x024, 0)
    arm(0x8000 | (READ_WORDS + 1))  # Paula can omit the last requested word.
    mark(3, 0x3A)
    wait_dma()
    mark(4, 0x3B)
    op(0x0801, 0x0003)  # Active-low write-protect sense.
    writable = branch_word(0x6600)
    compare(PROTECTED_READ)
    success = branch_word(0x6000)
    fix_branch(writable)
    compare(WRITABLE_READ)
    fix_branch(success)
    # Publish the terminal marker only after the color change.
    custom(0x180, 0x000F)
    mark(5, COMPLETED)
    op(0x60FE)
    for offset in mismatch_branches:
        fix_branch(offset)
    custom(0x180, 0x0F00)
    op(0x7400 | MISMATCH, 0x60FE)
    binary = program.getvalue()
    rom[0x100:0x100 + len(binary)] = binary
    return bytes(rom)

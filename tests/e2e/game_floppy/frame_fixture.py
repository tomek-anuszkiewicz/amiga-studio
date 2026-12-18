"""Author the two-drive guest and check its field handoff and full disk images."""

from io import BytesIO
import json
from struct import pack
from time import monotonic, sleep

from browser_extended_adf import PAL_REVOLUTION_CCK, WRITTEN_CELLS, WRITE_CELL_CCK, image
from browser_support import write_library_fixture


GAME_ID = "game-floppy-frame"
GAME_TITLE = "Two floppy writes"
DISK_IDS = ("frame-disk-zero", "frame-disk-one")
WAITING, WRITING, DONE = 0x51, 0x52, 0x53
PAYLOADS = (
    (0, 0x8002, 0x0020, 0, 0x1080, 0x0001, 0x0400, 0),
    (0, 0x1008, 0x0800, 0x0044, 0, 0x2020, 0x0010, 0),
)
TRACK_BYTES = (WRITTEN_CELLS + 7) // 8
ORIGINALS = tuple(image(bytes(TRACK_BYTES - 1) + bytes([padding]), cells=WRITTEN_CELLS)
                  for padding in (0x15, 0x0B))


def recording_rom():
    program = BytesIO()

    def op(*words):
        program.write(pack(">" + "H" * len(words), *words))

    def immediate(opcode, value, address):
        program.write(pack(">HHI", opcode, value, address))

    def custom(register, value):
        immediate(0x33FC, value, 0xDFF000 + register)

    def select_drive(value):
        immediate(0x13FC, value, 0xBFD100)

    def wait_bit(address, bit, branch):
        immediate(0x0839, bit, address)
        op(branch | 0xF6)  # Return to the absolute BTST.

    def wait_for_writable_drive():
        wait_bit(0xBFE001, 5, 0x6600)  # READY is low at speed.
        wait_bit(0xBFE001, 3, 0x6700)  # Write protect is low when protected.

    def wait_interrupt(bit):
        op(0x3E39, 0x00DF, 0xF01E, 0x0807, bit, 0x67F4)  # Poll INTREQR in D7.

    def record(drive):
        custom(0x09C, 0x0002)  # Clear the earlier DSKBLK request.
        custom(0x022, 0x2000 + drive * 0x20)
        length = 0xC000 | len(PAYLOADS[drive])
        custom(0x024, length)
        custom(0x024, length)
        wait_interrupt(1)  # DSKBLK.
        # DSKBLK can precede the end of the FIFO. Leave time for the guard
        # words and the final pulse to pass the head before disarming.
        op(0x363C, 399, 0x51CB, 0xFFFE)  # MOVE.W #399,D3; DBRA D3 to itself.
        custom(0x024, 0)

    op(0x46FC, 0x2700)  # Mask interrupts while polling.
    immediate(0x13FC, 0xFE, 0xBFE001)  # Release the ROM overlay.
    immediate(0x13FC, 0x01, 0xBFE201)
    immediate(0x13FC, 0xFF, 0xBFD100)
    immediate(0x13FC, 0xFF, 0xBFD300)
    select_drive(0x7F)  # Enable motor before selecting either drive.
    select_drive(0x77)
    select_drive(0x7F)
    select_drive(0x6F)
    custom(0x100, 0x0200)  # Non-interlaced display.
    custom(0x024, 0)
    custom(0x020, 0)
    custom(0x09E, 0x8100)  # Fast disk clock, without word sync.
    custom(0x096, 0x8210)  # Disk DMA and DMA master.
    for drive, words in enumerate(PAYLOADS):
        for index, word in enumerate(words):
            immediate(0x33FC, word, 0x2000 + drive * 0x20 + index * 2)
    wait_for_writable_drive()  # DF1 reaches READY last.
    select_drive(0x7F)
    select_drive(0x77)
    wait_for_writable_drive()

    op(0x7400 | WAITING)
    for _ in range(2):
        custom(0x09C, 0x0020)  # Clear and await two new VERTB requests.
        wait_interrupt(5)
    # VERTB follows the start of blanking. Wait until line 64 in this field
    # before arming disk DMA, leaving time to drain both writes before field end.
    op(0x3E39, 0x00DF, 0xF006, 0x0247, 0xFF00, 0x0C47, 0x4000, 0x66F0)
    op(0x7400 | WRITING)
    record(0)
    select_drive(0x7F)
    select_drive(0x6F)
    record(1)
    op(0x7400 | DONE, 0x60FE)

    rom = bytearray(256 * 1024)
    rom[:8] = pack(">II", 0x7F000, 0xFC0100)
    binary = program.getvalue()
    rom[0x100:0x100 + len(binary)] = binary
    return bytes(rom)


def prepare_library(output):
    disks = [({"id": disk, "filename": f"{disk}.adf", "allow_writing": True}, original)
             for disk, original in zip(DISK_IDS, ORIGINALS, strict=True)]
    game = write_library_fixture(
        output / "library", GAME_ID, GAME_TITLE, recording_rom(), disks=disks,
        mounted=(*DISK_IDS, None, None), configuration={"drives": [True, True, False, False]},
    )
    return game, tuple(game / "disks" / disk["filename"] for disk, _ in disks)


def expected_image(drive, gate):
    """Project only authored pulses onto the raw file's uniform cell grid."""
    original = ORIGINALS[drive]
    track = bytearray(original[-TRACK_BYTES:])
    seen = set()
    first_tick = gate["first_tick"]
    assert 0 <= first_tick < PAL_REVOLUTION_CCK, gate
    assert gate["ticks"] == len(PAYLOADS[drive]) * 16 * WRITE_CELL_CCK, gate
    for index, word in enumerate(PAYLOADS[drive]):
        for bit in range(16):
            if not word & (0x8000 >> bit):
                continue
            offset = (index * 16 + bit) * WRITE_CELL_CCK
            tick = (first_tick + offset) % PAL_REVOLUTION_CCK
            crossing = (tick * WRITTEN_CELLS + PAL_REVOLUTION_CCK // 2) // PAL_REVOLUTION_CCK
            cell = (crossing - 1) % WRITTEN_CELLS
            assert cell not in seen, f"DF{drive} pulses collide in raw cell {cell}"
            seen.add(cell)
            track[cell // 8] |= 0x80 >> (cell % 8)
    expected = original[:-TRACK_BYTES] + track
    assert expected != original, f"DF{drive} authored recording has no change"
    return expected


def wait_for_handoff(observe, output, generation):
    deadline = monotonic() + 30
    evidence = None
    try:
        while monotonic() < deadline:
            report = observe()
            if report is not None:
                evidence = report
                assert not evidence["early_collection"], evidence
                assert not evidence["interrupted"], evidence
                if evidence["target"] and len(evidence["enqueued"]) >= len(DISK_IDS):
                    return evidence, check_handoff(evidence, generation)
            sleep(0.025)
        raise AssertionError(f"Both tracks did not reach the mailbox: {evidence}")
    finally:
        (output / "field-handoff.json").write_text(json.dumps(evidence, indent=2), encoding="utf-8")


def check_handoff(evidence, generation):
    assert not evidence["early_collection"] and not evidence["interrupted"], evidence
    previous, target = evidence["previous"], evidence["target"]
    assert previous and previous["phase"] == WAITING and target["phase"] == DONE, evidence
    assert previous["field"] + 1 == target["field"] and previous["cck"] < target["cck"], evidence
    for boundary in (previous, target):
        assert boundary["generation"] == generation, boundary
        assert boundary["running"] and boundary["game"] and not boundary["interlaced"], boundary
        assert not boundary["gate_open"], boundary
    assert previous["pending_tracks"] in (None, 0) and not previous["pending"], previous
    assert target["pending_tracks"] == 2 and target["pending"], target
    gates, tracks, events = evidence["gates"], evidence["ready"], evidence["enqueued"]
    assert [(gate["drive"], gate["surface"]) for gate in gates] == [(0, 0), (1, 0)], gates
    assert len(tracks) == len(events) == len(DISK_IDS), evidence
    assert [track["drive"] for track in tracks] == [0, 1], tracks
    assert [event["track"]["drive"] for event in events] == [0, 1], events
    for key in ("mount_id", "binding"):
        first, second = (track[key] for track in tracks)
        assert first and second and first != second, tracks
    for disk, track, event in zip(DISK_IDS, tracks, events, strict=True):
        assert track["surface"] == 0 and track["disk_id"] == disk and track["sequence"] == 1, track
        assert event["track"] == track, event
        assert event["field"] == target["field"] and event["cck"] >= target["cck"], event
        assert event["generation"] == generation and event["running"] and event["game"], event
    return tuple(expected_image(drive, gate) for drive, gate in enumerate(gates))


def assert_image(drive, actual, expected):
    if actual != expected:
        offset = next((index for index, (seen, wanted) in enumerate(zip(actual, expected))
                       if seen != wanted), min(len(actual), len(expected)))
        raise AssertionError(
            f"DF{drive} image differs at byte {offset}: "
            f"read {actual[offset:offset + 8].hex()}, expected {expected[offset:offset + 8].hex()} "
            f"({len(actual)} bytes read, expected {len(expected)})"
        )

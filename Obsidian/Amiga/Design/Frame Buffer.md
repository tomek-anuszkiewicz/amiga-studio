---
title: "Frame Buffer"
aliases: ["FrameBuilder"]
tags: ["amiga", "design", "frame_builder", "video", "denise"]
category: "Design"
subsystem: "frame_builder"
status: "active"
created: 2026-09-19
updated: 2026-12-08
related: ["[Denise.md](Denise.md)", "[Agnus.md](Agnus.md)", "[GUI.md](Application/GUI.md)"]
tracked_paths:
  - "crates/frame_builder"
---
# Frame Buffer

The frame buffer holds rendered video pixels for display by the
[GUI](Application/GUI.md). [Agnus](Agnus.md) supplies display data and beam
timing. [Denise](Denise.md) uses them to build the image and stores it in
its `FrameBuilder` component.

`frame_builder` is a separate Cargo crate. Denise's [renderer](../../../crates/denise/src/render.rs) selects pixel
colors, gates display output and records collisions. The frame builder stores
the completed ARGB pixels in the appropriate field rows.

## Host color conversion

For host output, the conversion multiplies each RGB444 channel by 17 to expand
0..15 to 0..255 and sets alpha to opaque. It keeps the channel order, ignores the
unused upper four bits and leaves gamma and CRT correction unapplied.

## Visible storage

The framebuffer contains a fixed presentation rectangle. DIW registers, pixel
colors, firmware and short or long scanlines and fields leave its size and
position unchanged. The project selects 720 x 568 samples for PAL and 720 x 480
for NTSC. These are presentation dimensions chosen for the emulator. This
specification at commit `5f01bfc` records that the PAL dimensions matched the
measured size of the WinUAE viewport. The analog standards do not require these
digital raster dimensions.

The rectangle starts at receiver CCK 49 and at receiver line 28 for PAL or
line 21 for NTSC. These coordinates describe the receiver model. Their
relationship to the physical beam remains uncalibrated. Chip pipelines and
collision detection continue to advance outside the rectangle. Blanked parts
inside it appear black. The right edge crosses the horizontal counter wrap.
With visible output, the row finishes two CCKs after a short line and one
CCK after a long line.

The PAL image matched the corrected earlier emulator image cropped at (52, 4).
Across three identical fields, the output from the `cross1.adf` test floppy
matched a crop from an earlier emulator run with the disk DMA repair in place.
For the NTSC check, WinUAE 6.0.3 ran Kickstart 1.3 in OCS mode. It produced
high-resolution double-line output with centering disabled. All 345,600 RGB
samples matched the 720 x 480 rectangle at (16, 0) in its unfiltered 752 x 484
native capture. The comparison used no scaling, tolerance or masks and
establishes agreement for this configuration.
[Recorded video comparisons](../../../DIARY.md#18-video-from-visible-raster-storage-to-a-stable-image).

A fixed high-resolution, interlaced spatial grid preserves mixed-resolution
content, including changes within a line. A low-resolution pixel occupies two consecutive horizontal samples. A
non-interlaced line occupies two rows. Interlaced fields
occupy alternate rows. Storage reserves the PAL capacity once, with a fixed
row stride of 720 samples. The exposed slice contains exactly `width * height`
samples, without row padding. NTSC reuses the allocation's first 480 rows.
The builder draws directly into this grid without a separate intermediate
raster or a cropped or expanded presentation image.

Denise's [frame cursor](../../../crates/denise/src/frame_cursor.rs) translates
receiver timing into visible `frame_x` and `frame_y` coordinates. After the
counter wraps, the cursor keeps using the preceding row until HBLANK completes
it. The frame builder receives the final coordinates. It owns the pixel
storage and the geometry exposed to the host. It writes completed ARGB
samples directly to their final columns. With interlace off, it writes each
sample to both destination rows.
Finished rows stay where they were written. The builder clears missing row
tails and any rows a shorter field left unpainted in the current parity. The
opposite interlaced field stays intact.

Denise collects the four high-resolution output samples of each CCK before
storing them together. Pixel composition and the two-sample pipeline still
advance in their original order. At the visible edge, Denise stores only
complete pairs that fit within the row.

To upload the texture, the [GUI](Application/GUI.md#scaling-and-appearance) reads the visible prefix of each stored row
and applies the selected uniform scale. Saved previews use the same rectangle.
A fixed scale may clip the centered image at the viewport edges. Fit shows the
whole image. The GUI does not infer a crop from DIW or colors.

## Field assembly and snapshots

Denise derives field and visible-line boundaries from received equalization,
blank and horizontal strobes. After a line strobe, counter positions before
HBLANK still belong to the preceding row and keep its field parity. Vertical
blanking can suppress the final pixels at the field boundary. The first
partial field does not count as completed. Machine configuration selects the
fixed geometry before execution. Each finished field advances the field count.
Denise records the finished mode and parity before applying the incoming
layout. A progressive field completes one picture. In interlace, consecutive
opposite parities complete a picture and a fresh pair begins. A repeated
parity replaces the first half of the pair. Changing layout clears
incompatible rows. A reset, machine replacement, restore or jump in history
discards incomplete field pairs and image updates still waiting to reach the GUI.

The machine owner rotates exactly three fixed raw allocations on both hosts.
It always keeps one writable for raster assembly. To publish a picture, it
queues a read-only handle and switches to an available allocation. A published
allocation stays reserved while a queued message or the GUI holds its handle.
Reference counts protect the pixels from reuse during conversion without
holding a lock on the pixel bytes. The message carries the visible width and
height, row stride, field number and parity, completion flag, publication
sequence, machine generation and CCK for those pixels. The handoff adds no
full-raster transport copy or per-publication pixel allocation.

For example, the owner queues picture A. If A is unread when B finishes and C
is free, it queues B after A and draws into C. While A and B are both occupied,
the owner skips publication and draws the next raster in C. The missing
publications do not accumulate. The GUI can drain A and B, release A and
convert B if both are eligible. The owner can publish a later picture when an
allocation is free. Drawing and field assembly keep their normal cadence.
[GUI picture selection](Application/GUI.md#presenting-a-picture)

A complete progressive raster or woven pair covers all visible rows,
including black row tails and missing lines. The writer can start drawing
the next complete picture in the spare without copying the old picture.
Partial observation and exceptional gaps can read or copy untouched portions
of the preceding image. A request made after a confirmed stop observes the
logical raster at its exact CCK, including unchanged pixels and rows outside
the step's rendering. If both other allocations remain occupied, the owner
keeps that raster in its writable allocation until it can publish it.
Observation leaves the beam position, CCK, field and pair assembly unchanged.
[GUI stopped-picture request](Application/GUI.md#requesting-the-stopped-picture)

A snapshot captures the logical pixel values, including both field parities
and unused NTSC capacity, together with geometry and unfinished line and field
state. Restoration preserves subsequent mid-line output. Host claims on pixel
storage and image updates waiting for the GUI belong to the live session.
No pre-release snapshot compatibility is required.

## References

- [`crates/frame_builder`](../../../crates/frame_builder) implements the buffer.
- [`crates/denise`](../../../crates/denise) owns and fills the buffer.

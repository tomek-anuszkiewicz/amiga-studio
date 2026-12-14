# Component performance benchmarks

Use these native benchmarks to measure how much host time the emulator spends
on a fixed amount of work. Each case runs a deterministic fixture and checks
its output before accepting the measurement. The catalog describes the work
and checks in each fixture.

## Run the benchmarks

Run these commands from the repository root. Set up the pinned assembler
before running the CPU case or the full inventory. See the
[assembler setup](README.md#cpu-benchmark-entry-point).

```powershell
python tools/verify/verify.py bench components inventory
python tools/verify/verify.py bench components measure group agnus
python tools/verify/verify.py bench components check case CIA-01-cascade
python tools/verify/verify.py bench components compare RUN_DIRECTORY
```

`inventory` lists the exact IDs, workloads and platform without building.
Use `group` with `cpu`, `agnus`, `machine_loop` or `denise` to select a group.
Use `case` with an exact ID to measure or check one variant. Both commands
select the full native catalog when you omit the group or case.

## Peak measurement and comparison

Standalone and completion runs use the same measurement protocol.
Each case warms up for 250 ms and observes batches over 2.5 seconds of wall
time. Each batch resets or prepares the fixture, times its execution and checks
the observed work. For every verified batch boundary, the verifier uses the
first boundary at least 250 ms later, through the end of the observation. It
finds the window with the lowest execution time per verified unit. Reset,
setup and validation count toward the wall-time limits. A batch that crosses
the deadline is checked for correctness and excluded from the window search.

The report records the selected window, total work, fixture, build and source
identity. The case directory retains the prepared and measured workload
descriptions and the complete binary trace. The trace starts with an
eight-byte format signature followed by the actual warmup duration as an
unsigned 64-bit little-endian integer. Each subsequent record contains
three integers with the same encoding. They give the batch's ending wall time
since the start of observation, its execution duration and its verified units.
The wall time and execution duration are in nanoseconds. The first batch starts
at wall time zero. Each later batch starts at the preceding batch's end.

`measure` records valid timing evidence from the Windows MSVC build using a
qualified profile for profile-guided optimization (PGO). `check` uses the
approved Windows MSVC readings and each row's acceptance band. The rows
record the optimization mode and build settings required for comparison, so
builds with a stored or provisional profile can use the same reference when
their settings match. The report records the Cargo settings and the executable,
lockfile and profile digests to identify the measured build.
[Component performance reference](../../benchmarks/component_performance_reference.json)

`compare` repeats the comparison from the saved trace and workload without
running the benchmark again. The comparison requires the matching fixture,
verified work counts, unit, protocol and build settings. The fixture source hash
remains in the capture as provenance. The approved reference can use a different
source hash when the rest of the workload description agrees. A failed or
unverified case leaves independent cases available to run. The profile returns
failure if any required case fails or remains unverified.

To compare saved median measurements, use their corresponding reference
from Git history. [Historical median reader](component_performance_compare.py)

## CPU

Select `group cpu`. The [round-trip runner](../../crates/cpu_tests/benches/bench_instructions/runner/rle_roundtrip.rs)
executes the [guest program](../../benchmarks/cpu_workloads/rle_roundtrip/program.s)
on the cycle-stepped CPU with mapped memory.

| Case ID | Work measured | What the fixture checks | Timing unit |
| --- | --- | --- | --- |
| `cpu/rle_roundtrip` | Compress a fixed block into run-length packets and decompress it. | Exact encoded packets and restored bytes, preserved source and guards, checksum, end marker and final CPU state. One trip executes 8,701 instructions in 68,464 guest CPU clocks. | Block round trip |

## Blitter and Copper with supplied grants

Select `group agnus` to run the [Blitter and Copper fixtures](../../crates/agnus/benches/bench_agnus/bench_agnus_workloads.rs).
The Blitter block cases check the complete RAM image, including surrounding
bytes, transfer counts, final pointers and completion. The line cases also
check the read and write slots against the [expected line coordinates](../../crates/agnus/benches/bench_agnus/bench_agnus_blitter_line.rs).

| Case ID | Work measured | What the fixture checks | Timing unit |
| --- | --- | --- | --- |
| `BLT-01` | Write a held constant into a destination rectangle. | All 1,024 destination words become the constant, with zero source reads. | Destination word |
| `BLT-02` | Combine source words A and C with XOR in a descending block. | The destination equals the XOR of the two inputs, with two reads and one write per word. | Destination word |
| `BLT-03` | Select between source words B and C using A as a bit mask in a descending block. | Each destination bit comes from the selected input, with three reads and one write per word. | Destination word |
| `BLT-04-inclusive` | Fill descending rows from one source, retaining boundary bits where the fill includes them. | The filled pattern spans word boundaries and carry resets at each row. The fixture's first edge word `0x2418` yields `0x3c18`. | Destination word |
| `BLT-04-exclusive` | Fill the same descending rows in exclusive mode. | The exclusive pattern spans word boundaries and carry resets at each row. The first edge word `0x2418` yields `0x1c08`. | Destination word |
| `BLT-05` | XOR two sources, then apply inclusive fill to the resulting edges in a descending block. | Known filled spans across words and rows, with two reads and one write per destination word. | Destination word |
| `BLT-06` | Select between two images with a third source as the mask, then apply inclusive fill in a descending block. | Known filled spans across words and rows, with three reads and one write per destination word. | Destination word |
| `BLT-07-down-right` | Draw a 449-pixel line with rightward major steps and downward minor steps. | The expected pixels change, neighboring bits are preserved and each pixel uses one read and one write. | Line pixel |
| `BLT-07-up-left` | Draw a 449-pixel line with upward major steps and leftward minor steps. | The expected pixels change, neighboring bits are preserved and each pixel uses one read and one write. | Line pixel |
| `COP-01` | Fetch and execute a list of 512 Copper MOVEs with grants supplied. | Two word fetches per MOVE, the final list pointer and the ordered register and value pairs. | MOVE |

`BLT-02` and `BLT-05` use the same descending transfer addresses, as do
`BLT-03` and `BLT-06`. The inclusive fill cases use source words that produce
known fill boundaries.

## Copper, Agnus and DMA

Select `group machine_loop`. The fixtures cover [Copper list execution](../../crates/machine_loop/benches/bench_components/agnus_workloads/copper.rs),
[bus arbitration and beam progression](../../crates/machine_loop/benches/bench_components/agnus_workloads.rs),
[video transfers](../../crates/machine_loop/benches/bench_components/agnus_workloads/video_dma.rs)
and [audio and disk transfers through the machine](../../crates/machine_loop/benches/bench_components/agnus_workloads/peripheral_dma.rs).

| Case ID | Work measured | What the fixture checks | Timing unit |
| --- | --- | --- | --- |
| `COP-02` | Run a masked WAIT and SKIP list while bitplane DMA competes with the Copper. | Six waiting CCKs, four denied fetches without advancing the pointer, eight ordered word fetches and only the final MOVE emitted. | List |
| `AGN-01-light` | Arbitrate one scanline with refresh and periodic CPU requests. | The slot-owner sequence, owner counts, whether Chip RAM is blocked and the first CPU grant. | CCK |
| `AGN-01-contended` | Arbitrate one scanline with concurrent display, Copper, Blitter, CPU and fixed DMA requests. | The slot-owner sequence, owner counts, whether Chip RAM is blocked and when the CPU first wins a slot. | CCK |
| `AGN-02-lores` | Fetch two low-resolution rows from two bitplanes in Chip RAM. | 20 words per plane and row, with the expected values, last slots and row pointer adjustments. | Two-plane row |
| `AGN-02-hires` | Fetch two high-resolution rows from two bitplanes in Chip RAM. | 40 words per plane and row, with the expected values, last slots and row pointer adjustments. | Two-plane row |
| `AGN-03` | Fetch control and data for eight sprite streams while a bitplane takes one sprite slot. | 63 sprite words in order, two bitplane words, the denied fetch and the final pointer and stop state of each stream. | CCK |
| `AGN-04-pal` | Advance the PAL beam through two interlaced fields with refresh. | The 312- and 313-line field boundaries, 227 CCKs per line, refresh grants and return to the initial beam position. | CCK |
| `AGN-04-ntsc` | Advance the NTSC beam through two interlaced fields with refresh. | The 262- and 263-line field boundaries, alternating 227- and 228-CCK lines, refresh grants and return to the initial beam position. | CCK |
| `AGN-05-audio` | Move Chip RAM words through Agnus to all four Paula audio channels. | Twelve deliveries in the expected slots, one restart read per channel, and the pointers and words received by Paula. | Audio word |
| `AGN-05-disk-read` | Transfer three words from Paula's disk read queue to Chip RAM, then grant an empty slot. | The delivered RAM words, guards and pointer increments. The empty slot leaves the next word, pointer and length unchanged. | Disk word |
| `AGN-05-disk-write` | Fetch three Chip RAM words into Paula's disk write queue. | The ordered words accepted by Paula, grant slots, pointer advance, remaining length and intact RAM guards. | Disk word |

## Paula

Select `group machine_loop` for the [Paula fixtures](../../crates/machine_loop/benches/bench_components/paula_workloads.rs).

| Case ID | Work measured | What the fixture checks | Timing unit |
| --- | --- | --- | --- |
| `PAU-01-active` | Step four audio DMA channels at different periods with scheduled data words and mixing. | The replay checks requests, signed sample transitions, reloads and interrupts. Timed batches check grant receipts and stereo samples. | CCK |
| `PAU-01-quiet` | Step quiet channels over the same number of CCKs with sample generation enabled. | The replay checks for no channel activity. Timed batches check the silent stereo output and sample clock. | CCK |
| `PAU-02-filter-off` | Step manually supplied audio words through four channels, mix with the filter off and drain the sample queue. | Ordered left and right PCM values, partial drain counts, an empty queue and idle channels at the end. | Stereo pair |
| `PAU-02-filter-on` | Run the same channel stepping, mixing and drains with the filter enabled. | Ordered filtered PCM values, including the response after transitions, and the same drain and end conditions. | Stereo pair |
| `PAU-03-read-empty` | Feed read pulses through disk sync and word assembly, draining the queue before the final word arrives. | Three ordered transfers, the last assembled word dropped, sync and completion timing, and the queue state at word boundaries. | CCK |
| `PAU-03-read-queued` | Feed the same read pulses while leaving a word queued at the final-word boundary. | Four ordered transfers, including the queued final word, sync and completion timing, and the queue state at word boundaries. | CCK |
| `PAU-03-write` | Feed three words into the disk write queue and clock their bits out. | The serialized bits and write pins at each CCK, queue acceptance and block completion. | CCK |
| `PAU-04-stable` | Repeatedly evaluate interrupt priority with identical prepared states grouped together. | The returned levels stay stable within each group. Setup checks pending bits through request, mask and acknowledgment changes. | Priority evaluation |
| `PAU-04-changing` | Interleave the same prepared interrupt states to change priority frequently. | The exact repeating priority sequence. Setup checks the same pending bits as the stable case. | Priority evaluation |

## Memory and CIAs

Select `group machine_loop` for the [CIA and memory fixtures](../../crates/machine_loop/benches/bench_components/cia_memory_workloads.rs).

| Case ID | Work measured | What the fixture checks | Timing unit |
| --- | --- | --- | --- |
| `MEM-01-contiguous` | Write and read consecutive words in physical Chip RAM. | Accepted transfer counts and readback, with the complete RAM image and guard bytes checked. | Word transfer |
| `MEM-01-stride` | Write and read words spaced 62 bytes apart in physical Chip RAM. | The same transfer counts and readback checks, with the gaps and guards preserved. | Word transfer |
| `MEM-02-ready` | Route CPU byte and word accesses through the motherboard bus to ready Chip RAM. | Read values, byte lanes, final RAM image and successful accesses without waits. | Completed transfer |
| `MEM-02-contention` | Route the same accesses with scripted bus denials and retries. | The expected waits, no mutation on denied attempts, and the same completed reads and final RAM image. | Completed transfer |
| `CIA-01-stopped` | Step one CIA with both timers stopped. | E-clock phase, unchanged counter values and no timer interrupt. | CCK |
| `CIA-01-cascade` | Step Timer A through repeated underflows while Timer B counts those underflows. | E-clock phase, counter transitions, underflows and interrupt latching and clearing. | CCK |

## Input connectors

Select `group machine_loop` for the [game-port and keyboard fixtures](../../crates/machine_loop/benches/bench_components/input_workloads.rs).

| Case ID | Work measured | What the fixture checks | Timing unit |
| --- | --- | --- | --- |
| `PORT-01-idle` | Step the game ports with a stationary mouse and untouched joystick. | Both connectors' direction and fire signals remain at their idle levels. | CCK |
| `PORT-01-active` | Apply alternating horizontal mouse movements, joystick directions and fire states. | The mouse direction-pin sequences, joystick contacts and fire signals, and both groups of direction pins high at the end. | CCK |
| `KEY-01-idle` | Step the keyboard after its startup exchange with no key events. | No rising clock edges during the timed span and both pins high at the end. | CCK |
| `KEY-01-active` | After an idle interval, send eight alternating press and release bytes with scripted host acknowledgments. | The first edge timing, eight ordered bits per byte, no rising clock edges during acknowledgments and both pins high at the end. | CCK |

## Denise and frame builder

Select `group denise`. The [Denise fixture](../../crates/denise/benches/bench_denise/bench_denise_rendering.rs)
steps the receiver and checks the resulting raster. The
[frame builder fixture](../../crates/denise/benches/bench_denise/bench_denise_frame_buffer.rs)
starts with composed color samples and measures writing and finishing fields.

| Case ID | Work measured | What the fixture checks | Timing unit |
| --- | --- | --- | --- |
| `DEN-01-lores` | Render supplied two-plane words in low resolution. | The expected palette colors, two samples per source pixel and consumed plane words. | Row |
| `DEN-01-hires` | Render supplied two-plane words in high resolution. | The expected palette colors, one sample per source pixel and consumed plane words. | Row |
| `DEN-02-separated` | Render a playfield and two sprites at separated positions with collisions enabled. | Expected raster colors and a zero collision register throughout the observed points. | Row |
| `DEN-02-overlap` | Render the same sprite channels and playfield with overlapping positions. | The priority-selected colors and collision bits at the first overlap, including the hidden sprite. Reading the collision register clears it. | Row |
| `DEN-03-dual-playfield` | Render supplied words as two overlapping playfields. | The colors of each field, the foreground field's priority when both are opaque and the border where both are transparent. | Row |
| `DEN-03-ham` | Render a span in Hold-And-Modify mode. | The palette color followed by the expected changes to individual components of the held color. | Row |
| `DEN-03-ehb` | Render a span in Extra Half-Brite mode. | The expected full-bright and half-bright palette colors. | Row |
| `DEN-03-blank` | Clock bitplanes and sprites during vertical blanking. | The raster stays black while both pixel streams advance and sprite collisions still latch. | Row |
| `DEN-04-separated` | Serialize two separate 16-pixel sprites over a playfield. | Both pixel sequences, their separate palette groups and the playfield visible through transparent pixels. | Row |
| `DEN-04-attached` | Serialize an attached sprite pair at one position over a playfield. | The combined four-bit colors and the playfield visible when both sprite codes are transparent. | Row |
| `FRM-01-progressive` | Write patterned samples, clear unused row tails and finish a progressive field. | Duplicated output rows, black tails and unwritten rows, completed field state and output geometry. | Field |
| `FRM-01-interlaced-exchange` | Write one parity of interlaced rows, clear tails, finish the field and hand off its buffer. | Exact colors in the new rows, preservation of earlier rows of the other parity, black tails and handoff of the completed allocation. | Field |

# Measurement Tools and Evidence

## Profiler Selection

[Clippy](https://doc.rust-lang.org/clippy/) performs static linting, including
performance suggestions. It does not measure where execution time is spent.
[samply](https://github.com/mstange/samply) is a sampling profiler. Before
choosing a command, check the installed profiler's help and platform
requirements. A tool you found in another checkout or an old temporary
directory may be unavailable or configured differently here.

The November 13 native investigations captured warmed machine execution with
Very Sleepy and used samply symbolication with matching PDBs to recover inline
frames. If retained, `.agent/tmp/profiling-kickstart/` contains `profile_machine.py`,
`symbolicate_inline.py` and analysis helpers. Later experiments under
`.agent/tmp/core-performance-stage1/`, `.agent/tmp/core-performance-stage2/` and
`.agent/tmp/sprite-line-buffer/` contain frozen builds and measurement drivers.
These are disposable historical artifacts, not supported tooling entry points.
Inspect their paths, workload assumptions, timing boundaries, symbol matching and
source manifests before reuse. Do not promote or repair that infrastructure
unless the current experiment needs it.

Use an optimized build with usable symbols. Preserve its executable and PDB (or
target-equivalent symbols) together before another build overwrites them. The
workspace's `verification` profile retains debug assertions and overflow checks.
Use its timings only to evaluate performance under that profile. Record any
compiler or environment overrides and use equivalent settings for baseline and
candidate.

Report the selected thread and stack root, capture interval, what the sample
weights represent and any unresolved symbols. If a sample's inline attribution
is ambiguous, inspect the code generated for the exact binary. Use address
ranges and symbol corrections from that binary. Profile separately from
throughput timing.

## CPU Measurements and Correctness

Use the maintained [benchmark catalog](../../../../benchmarks/m68k/README.md) and
[verification command reference](../../../../tools/verify/README.md#cpu-benchmark-entry-point).
From the repository root, a focused example is:

```powershell
python tools/verify/verify.py runner bench mnemonic ABCD
python tools/verify/verify.py test runner singlestep case test_abcd sample 50
```

Select the actual affected instructions and appropriate correctness coverage.
The first command measures execution time. The second checks 50 reference
vectors for correctness. Choose a sample suited to the change. Use `--plan`
to see the selection before running either command.

The CPU benchmark measures whole guest programs, including their helpers and
stepping. Isolated arithmetic latency, chipset contention and whole
Amiga throughput need their own measurements. Preserve the runner's measurement
policy. When interleaving filtered runs, explicitly choose compatible workloads
for comparison. Automatic previous-run selection expects a completed full run.
Report all relevant series and noise. Assess the usefulness of a gain
independently of the analyzer's display thresholds.

Filtered runs keep reports in their run directories. A successful full run with
default settings also replaces tracked current snapshots and reports. Inspect
existing changes before selecting that operation. The approved baseline changes
only through the existing reference-approval procedure.

## Whole-Machine and Presentation Measurements

For combined CPU/chipset activity, use the maintained
[mixed game scene](../../../../tests/mixed_scene/README.md).
The GUI boots its ADF with an external Kickstart 1.3 ROM. The native example
separates an activity audit from repeatable timed series, including synthetic
input and audio draining. The
[FPS regression cases](../../../../tests/mixed_scene/README.md#run-the-fps-regression-cases)
show how to run and interpret measurements of uncapped machine loops and Game
playback on desktop and in the browser.

Inspect the current public machine stepping API and existing harness before
building a diagnostic. Historical `machine_bench.rs` experiments called the
normal `step_frame` path, retaining pixel generation while excluding GUI and
pacing. They are not a maintained whole-machine benchmark command. If no suitable
harness remains, create only the minimal disposable diagnostic needed for the
requested measurement; do not revive retired verification workloads.

The earlier A-B-B-A comparisons used 300 warmup frames and several 500-frame
series per run. Treat these as starting examples, not universal constants.
Choose sufficient steady-state work for the observed noise and question. Record
affinity, power settings and competing load consistently; include process CPU
time when wall-time variation needs explanation. Never combine results from
different baseline snapshots into one before/after pair.

Use active scenes that exercise both the work the change would save and the
work it would still have to do to keep any derived state current.
Depending on the proposed change, enable DMA and output or exercise collisions,
register changes or active inputs. Confirm that the intended activity occurs.
Identify which evidence comes from a ROM, a synthetic workload or a real guest. For GUI or browser
conclusions, measure the claimed execution path. A native headless result or
a Wasm compile leaves that path's performance unmeasured.

## Designing a Mixed Guest Workload

When a combined scene is requested, use a deterministic guest program that runs
the CPU, accesses Chip RAM, writes custom registers and schedules concurrent DMA.
Useful work includes moving and overlapping sprites, sprite/playfield collisions,
scrolling bitplanes, Copper raster changes, repeated Blitter operations and audio
DMA with nonzero samples. Fixed data or a fixed random seed makes comparisons
repeatable; visual polish is unnecessary.

Boot the [Mixed Scene disk image](../../../../tests/mixed_scene/mixed_scene.adf)
to see a combined workload that initializes its display and drives concurrent
DMA from guest code. Component integration fixtures under
[machine tests](../../../../crates/machine_loop/tests) cover Copper, Blitter,
audio and sprite behavior. The historical sprite performance scenes stopped the
CPU and left sustained CPU work under competing DMA unmeasured.

Have the host load the program and data, set the initial CPU state and step
the machine normally. Keep ongoing scene updates on guest CPU or Copper paths
so the workload exercises decoding, propagation, arbitration and waits. Use
a repeatable schedule with both stable output and changes that invalidate
caches. Compare runs with equivalent completed guest work. Check for missed
updates or fewer completed blits before attributing shorter times to the
optimization.

Before timing, verify guest progress, completed blits, active sprite output and
collisions, display changes and nonzero audio production. Account for audio
buffer consumption so a full buffer does not silently change the measured work.
Keep detailed counters and output/state checks outside the timed build or region.
Report fixed-work throughput and variability separately from behavioral checks;
do not introduce a machine-dependent timing pass/fail gate. This scene complements
focused benchmarks and eventual real-game runs; it cannot establish performance
or compatibility for every game.

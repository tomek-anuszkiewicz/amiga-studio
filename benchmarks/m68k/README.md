# M68000 CPU Performance Tests

The catalog measures the host time spent running selected M68000 instruction
forms, addressing modes, and execution paths. Each case contains `program.s`
and `case.json` and uses the shared counts and timing settings in
[`config.json`](config.json). The
[runner](../../crates/test_runner/benches/bench_instructions/runner.rs) assembles
each program, initializes the CPU and memory, and runs the program to its end marker.

## Run

From the repository root, install the pinned assembler and the monitor dependency
once.

```powershell
./tools/bootstrap/bootstrap.ps1 -Assembler
python -m pip install -r tools/verify/requirements.txt
```

Use the first command to measure the complete catalog or the second to measure
one case.

```powershell
python tools/verify/verify.py runner bench
python tools/verify/verify.py runner bench case add/add_w_d1_postincrement
```

For selectors, shortened runs, analysis, and snapshot refresh requirements, see the
[verification reference](../../tools/verify/README.md#cpu-benchmark-entry-point).

## Interpret results

By default, the runner measures each case in three series with at least 400 ms
of timed execution per series. It resets the CPU and memory outside the timer.
All executed instructions, including helpers, contribute to the measured time.
The nanoseconds per target metric divides the whole program's time by the number
of target instructions it ran. To measure one instruction's latency, use a
method that isolates it from the surrounding program.

The runner checks execution bounds and the consistency of instruction and
CPU-clock counts. The benchmark leaves comparisons of the final registers,
flags and memory with expected values to CPU correctness tests. The benchmarks
run CPU workloads without the chipset or competition for Chip RAM, so
measuring full Amiga throughput requires a separate run.

Reports go to `benchmarks/results/<run-id>/`. The runner puts disposable
assembled files under `.agent/tmp/benchmarks/cpu_performance_tests/`. A successful
full-catalog run with default settings updates the current JSON and CSV snapshot
and its anomaly reports under `benchmarks/`. A filtered run writes its own
reports. The command
`python tools/verify/verify.py runner refresh benchmarks/results/<run-id>`
can update matching cases in the current snapshot from a completed, undisturbed
filtered run when the records establish equivalent host conditions. The tool
also checks the settings, workload fingerprint, target count and CPU clocks
before replacing the selected rows. It records their source runs and
regenerates the anomaly reports from the combined snapshot. New runs leave
host equivalence unverified, so filtered refresh and timing percentages
against the previous run or approved baseline are unavailable.
The reports still compare related cases from the same run and record load
disturbances.

Use the [current anomaly report](../m68k_benchmark_anomaly_report.md) to find
measurements to investigate, including load disturbances, comparison gaps and
large differences between series. Consult the corresponding case data before
attributing a difference to the emulator or the host.
To promote the current snapshot to the approved baseline, obtain approval for
the complete JSON and CSV pair. The approved files are
[`m68k_benchmark_baseline.json`](../m68k_benchmark_baseline.json) and
[`m68k_benchmark_baseline.csv`](../m68k_benchmark_baseline.csv).

See the [benchmark specification](../../Obsidian/Amiga/Design/Performance/CPU%20Instruction%20Benchmarking.md)
for measurement policy, comparisons, and baseline approval. For case format and
execution details, consult the existing cases and the
[runner](../../crates/test_runner/benches/bench_instructions/runner.rs).

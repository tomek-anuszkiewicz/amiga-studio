# Optimization measurement and acceptance criteria

An optimization explains why less work is needed and why the remainder is sufficient.
A speedup does not justify obscure control flow, special-case hacks or extra coupling.
Preserve meaningful registers, signals, phases and units. Documented hardware
encodings and local table indices are valid; private cache indices, packed execution
hints and sentinel values must not become chip-to-chip control backchannels.

Local derived state needs simple dependencies and effective update points. Reject
scattered invalidation, hidden ordering and another independently writable device
model. Useful mechanisms include simpler arithmetic over established ranges,
visiting occupied/active entries, stable decoding at effective input changes,
on-demand inspection, small immutable mappings, direct final-buffer writes and
clearing only known-invalid regions. These are inspection prompts, not blanket
permission to apply every technique.

## Baseline and frequency

Identify the exact source used in each measurement or diagnostic, including
local changes. Record the compiler, features, settings, executable and matching
symbols. Include local
changes when using a commit ID to identify the source. Preserve baseline
artifacts before rebuilding and leave other contributors' source and index
entries intact. Before reusing an old disposable diagnostic, check its workload,
boundaries, identities and assumptions.

Choose the specific boundary for the measurement. It may cover core throughput,
instruction cost, GUI responsiveness, presentation or browser execution.
Separate emulation, buffer conversion,
upload/drawing and pacing. Capped display FPS is not core throughput. Preserve
normal pixel/audio generation unless explicitly isolating it. Record PAL/NTSC,
machine configuration, ROM/input identity, fixed frames/instructions, warmup and
whether GUI/pacing are included.

Profile warmed optimized execution and resolve inline frames with exact symbols.
Sample weights are not call counts or hardware cycles. Inspect frequent paths even
when sampling cannot resolve small savings; source operation counts are not timings.
Look for repeated register decoding, empty-capacity scans, temporary arrays/copies,
duplicate consumers, unnecessary conversions and repeated dispatch/checks.
Inspect optimized instructions when actual cost is uncertain.

Use bounded counters only to resolve questions about unknown calls, changed
inputs, occupied entries, active channels or writes. Compare output and state
from the diagnostic run with the unmodified path. Measure speed without
instrumentation. An idle observation shows occupancy at the time of observation.
To establish maximum occupancy, check when and how many entries can be occupied.
Use frequency times estimated cost to help prioritize candidates. Rank them
by likely total savings, how well measurements or diagnostics support the
estimate, complexity and risk, without applying a minimum percentage. Use measurements to establish savings.

## Timing and correctness

When proposing to skip work or cache a result, trace applied writes, DMA, reset,
clone, restore, inspection and mid-line changes. Account for the cost of
building and invalidating the cache and the work that still runs when the
device is active. Use existing state to identify inactivity when it gives
enough information.
Preserve observable phases, write ordering, bus waits, read side effects, interrupts,
collisions and snapshot continuation. Precomputed output must not apply future
effects early. Stable levels may skip redundant delivery; repeated strobes/writes
can remain distinct events. Host input collection does not authorize reduced guest
sampling. Changing guest timing is a requirement decision.

Keep the baseline and candidate comparable in compiler, features, workload,
warmup and host conditions. Repeat unprofiled A/B measurements. Interleave
versions, for example in A-B-B-A order, to expose drift. Avoid concurrent
builds, tests and profilers. Report the sample count, spread and disturbed runs
and retain results that complicate the comparison. Include idle and active
cases, transitions and frequent invalidation.
For core changes measure whole-machine execution when available; a small focused
gain may be useful while whole-machine effect remains below noise.
Preserve native/Wasm builds. Measure the browser path when the proposed change
claims to improve browser performance.

Report absolute time and relative change with units and scope. Frame-time reduction
and throughput increase use different denominators. A higher sampled share after
other work shrinks is not itself a regression. Comparing output and state with the original shows whether the change preserves
the starting model. Establish hardware behavior independently, and check CPU
behavior against reference vectors. Keep goldens, timing references, comparison masks and
acceptance criteria intact.

Follow the selected behavioral scenarios and meaningful focused checks.
Refresh profiling only when changed code/workloads invalidate cost ranking or a
specific next decision needs more data to assess the cost. Tiny edits do not
require broad audits, reference surveys or all-workload campaigns. Uncertain results require a bounded,
concrete next approach; the operation cannot repeat indefinitely or silently accept
a new tradeoff. Final retained changes compare directly with the original baseline,
including any correctness correction. Do not add independent percentage gains.

## Required candidate report

Create or update `micro-optimizations.md` in the directory for the task's reports
and measurements unless the user explicitly chose another destination or
conversation-only delivery. Link it
from the invocation result. Scale detail to the assigned scope, with no candidate quota.

For each stable candidate ID, record status, priority and the file or function.
Describe the unnecessary work, its observed cost and frequency, and the proposed
formula, guard or data flow. Explain why the change is valid, what it depends on,
when it needs updates, what it costs in memory and maintenance and which behavior
it could affect.
Explain what remains after previous improvements. Include independently expected
correctness checks and a bounded comparison that can decide the proposal.
Algebraic identity proves neither full device behavior nor speed.

Identify what the current run established, which results come from earlier
work and which ideas are hypotheses. Record the source and build, workloads, limits,
profiles, diagnostics, disassembly and any missing results.
Record rejected ideas and the reasons, such as work already eliminated by the
compiler, a slower guard or table, insufficient measurements or diagnostics,
or excessive complexity. Record actual checks, before/after spread, active/idle
results and remaining opportunities. Unmeasured candidates have no
invented percentage. Refresh statuses against final source and do not recommend
already completed work. Plans remain under `.agent/tasks/`; durable lessons belong
in a few supported project examples rather than a copy of every run.

## Call tree format

The primary function-level result preserves calling contexts; a function may occur
on multiple branches. Saved HTML uses expandable rows. A flat ranking can supplement
the tree, not replace candidate inspection. Show together:

| Column | Meaning |
| --- | --- |
| Branch % capture | Function and all descendants relative to the whole captured thread. |
| Self % capture | Function's own work excluding descendants, with the same denominator. |
| Children % capture | All descendant work: branch minus self, without overlapping double counts. |

Before rounding, Branch = Self + Children. Never use percent of parent or normalize
a selected subtree to 100%. Expansion, filtering and root changes preserve all
denominators/percentages. Above the tree show selected root share and share outside
it. Sampled milliseconds are estimated capture-interval time, not measured per-call
duration or exact CPU/GPU time.

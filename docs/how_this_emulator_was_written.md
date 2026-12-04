# How This Emulator Was Written: Pair-Programming with an AI Agent

We built an Amiga 500 emulator in Rust that models behavior at the level of
individual clock phases. I directed the architecture, and an AI agent wrote
the implementation, tests and documentation. We developed each subsystem
from a small working example and used tests and independent references to
check what the agent added. For the current project, start with the
[architecture](architecture.md), [testing](testing.md) and [agent collaboration](ai_agents.md)
guides.

---

## 1. The Engineer Directed the Architecture

The agent wrote the Rust implementation, from
CPU state machine micro-steps and bus arbitration checks to co-processor
pipelines. I left the proposals, design and writing of individual tests to the
agent. It ran unit tests, multi-chip integration suites, GUI harnesses and
automated architecture checks. Those results covered the behavior each check
exercised.

When I started, I did not know the hardware inside and out or have its details
memorized. This project was my first experience with Rust, and I am still
learning parts of the language.

I set the system boundaries, debated trade-offs with the agent and designed
the overall verification harness. The agent turned those decisions into code.

---

## 2. Establish the Pattern on One Working Example

Asking the agent to generate a whole subsystem from a large prompt made its
design harder to check and maintain. We called the smallest working example
the **"minimal frame."** We checked the architecture on that example before
the agent extended it to the rest of the subsystem.

```mermaid
flowchart TD
    A["1. Explore Hardware Constraints\n(Analyze reference manuals & bus timing)"] --> B["2. Debate the Architecture\n(Agent proposes designs; human challenges trade-offs)"]
    B --> C["3. Build the 'Minimal Frame'\n(Prove on 1 instruction, 1 bus cycle, or 1 clock phase)"]
    C --> D["4. Lock In the Pattern\n(Codify rules, canonical steps, and invariants)"]
    D --> E["5. Unleash Automated Scale-Out\n(Agent scales across subsystem under strict test gates)"]
```

Before implementing hundreds of instructions or complex co-processor pipelines,
we proved a small set of behaviors.

- We followed a bus cycle through its discrete sub-clock phases.
- We showed how the memory bus handles wait states when co-processor DMA blocks the CPU.
- We showed how chips communicate without circular reference handles (`Rc<RefCell<...>>`).
- We traced how interrupt priority signals reach the CPU.

Once we verified a pattern on one instruction or clock phase, we wrote down the
steps and the agent applied them across the subsystem.

### Use Recurring Failures to Improve Checks and Instructions
When the agent made a mistake or took a shortcut, we looked for the missing rule,
skill or architectural constraint. I kept code changes with the agent.

For recurring failures, we updated our operational rules (`.agents/rules/`),
skill recipes (`.agents/skills/`) and architecture checks. Those changes reduced
repeated mistakes. We still had to check and review each change.

---

## 3. Checks for Behavior, Host Cost and Architecture

Code can compile and pass basic tests while giving the wrong results on a
hardware workload. We used external reference inputs, measured host cost and
ran the agent-authored tests and checks below to answer different questions.

```mermaid
flowchart TD
    subgraph External["1. External CPU Vectors and Amiga Tests"]
        A["Tom Harte SingleStepTests\n(1M+ Generated CPU Vectors)"]
        B["vAmigaTS\n(Real Machine Code Timing Tests)"]
    end
    subgraph HostPerf["2. Host Performance Guardrails"]
        C["Whole-Program CPU Benchmarks\n(Host Cost and Comparison Limits)"]
    end
    subgraph AutoHarness["3. Agent-Authored Test Spectrum"]
        D["Multi-Chip Bus Handshakes & Integration"]
        E["Headless GUI Integration (egui_kittest + wgpu)"]
        F["Automated Architecture Gates (Rust file length and core source checks)"]
        G["Demonstrated Defect Before Repair"]
    end
    External --> HostPerf --> AutoHarness
```

### A. CPU Reference Vectors and Hardware Tests (Tom Harte & vAmigaTS)
- **1 Million+ Generated CPU Vectors.** We imported 124 SingleStep suites generated from a software 68000 implementation. The harness compares final CPU state, instruction clocks and timed bus transactions against the reference records. A mismatch identifies a case to investigate. A match establishes agreement with the software reference for that case. A claim about a physical 68000 requires checks against sources that describe or measure the chip.
- **Amiga Hardware Timing Tests.** External Amiga tests provide reference behavior for chipset synchronization, beam timing, bus priority and timers. We retired the earlier capture/execution harness. The roadmap has separate open items for bringing up native guest execution and establishing current automated acceptance. Verifying the present chipset requires running the workloads on the current emulator and comparing the results with the reference behavior.

### B. Whole-Program CPU Benchmarks
The earlier benchmark engine classified spikes in the cost of instruction
families, differences by addressing mode and variation between runs. We retired
that runner and its Type A/B/C classification. The current
[whole-program CPU benchmark](../Obsidian/Amiga/Design/Performance/CPU%20Instruction%20Benchmarking.md)
reports execution time on the host separately from clocks counted in the
emulator and explains the limits of those comparisons. To attribute a timing
spike or jitter to the host pipeline or branch predictor, investigate the host's
execution to confirm the cause.

### C. Agent-Authored Tests and Architecture Checks
The agent authored and maintained the unit tests, multi-chip integration tests,
headless GUI tests and architecture checks. The architecture checks enforce an
800-line limit on production Rust files, with listed exceptions. A separate
check scans core emulator source for the literal patterns `.unwrap()` and
`.expect(`. Runtime tests show what happened on the paths they exercised.

**Repro-First** means demonstrating the defect before repair, using a focused
test, trace or measurement suited to the question. Regression tests protect
meaningful behavior and identified risks.

---

## 4. Flat Crate Layout and Explicit Ownership

### Crate Layout and Chip Ownership
We deliberately kept the directory structure flat.
- **Flat Crate Layout:** Crates live directly under `crates/*` (e.g. `crates/cpu`, `crates/memory_bus`, `crates/debugger`, `crates/gui`).
- **Flat Modules:** CPU instructions reside directly under `crates/cpu/src/instructions/<mnemonic>.rs` without nested directories.

The top-level machine struct owns the subsystems directly. It models bus
contention and co-processor scheduling through one-way borrows and explicit
event queues. The ownership rules forbid shared mutable pointers (`Rc<RefCell<...>>`).

### How the Debugger Groups Related Code
Each module keeps related behavior together in one file. In the
debugger source under [`crates/debugger/src/`](../crates/debugger/src/),
`assembler/operands.rs` parses raw hexadecimal input and assembly operands,
and `assembler.rs` selects encodings by mnemonic and emits instruction words.
The `breakpoints.rs` module checks whether a breakpoint matches. The
`temporal.rs` module manages the ring buffers that store past CPU states, and
`stepping.rs` controls execution.

> [!NOTE]
> **A DSP Detour: Standalone Anti-Aliasing (BLEP)**
> We implemented Band-Limited Steps (BLEP) to reduce digital audio aliasing
> from variable-rate sound channels. The standalone Rust tool, [`tools/blep_generator`](../tools/blep_generator/),
> derives sinc pulses, minimum-phase transforms and analog filter curves from
> first principles, with zero external dependencies.

---

## Key Takeaways for Building with AI

1. Give the agent architectural constraints and let it write the code, tests
   and documentation within them.
2. Ask the agent to reproduce and fix defects. For recurring mistakes, review
   whether instructions or tests could catch them earlier.
3. Compare emulated behavior with independent sources such as hardware
   manuals and physical captures. Measure host performance on its own
   workload and report what each check exercised.
4. Verify the architecture on one instruction or one bus cycle before
   applying the pattern across the subsystem.
5. Keep related source easy to find and give components explicit owners so
   the emulator core can coordinate them with ordinary Rust borrows.

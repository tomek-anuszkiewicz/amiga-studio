---
title: "Motorola 68000 DIVU & DIVS Cycle-Accurate Timing Analysis"
aliases:
  - "DIVU & DIVS Timing Analysis"
  - "68000 Division Cycles"
  - "Pasti DIVU/DIVS Analysis"
tags:
  - amiga
  - reference
  - m68k
  - m68000
  - cpu
  - microcode
  - timing-analysis
  - reverse-engineering
category: "Reference"
subsystem: "m68000"
status: "active"
created: 2026-09-02
updated: 2026-12-04
related:
  - "[CPU Motorola M68000.md](../Design/CPU%20Motorola%20M68000.md)"
  - "[CPU Micro-Step State Machine.md](../Design/CPU%20Micro-Step%20State%20Machine.md)"
properties:
  processor: "Motorola 68000 (NMOS)"
  granularity: "CPU clocks (mcycles * 2)"
  clock_relation: "One unit of the C routines' mcycles tally equals two CPU clocks"
  instruction_types: ["DIVU.W", "DIVS.W"]
  original_author: "Jorge Cwik (Pasti Project)"
  original_artifact: "Raw C source routines (getDivu68kCycles, getDivs68kCycles)"
---

> [!NOTE] Who wrote the original code and how this note uses it
> **Original Reverse-Engineering & Code:** Jorge Cwik (*Pasti* project, Atari ST / M68000 hardware reverse-engineering)  
> **Original Artifact:** Standalone C source implementation functions (`getDivu68kCycles()` and `getDivs68kCycles()`) circulated within the retrocomputing and emulator development community (e.g. Atari-Forum, Hatari, WinUAE, MAME).  
> **Origin of This Document:** The original artifact provided raw C source code routines without comprehensive prose explanations, mathematical derivations, or microcode phase mappings. This document was authored for the Amiga 500 emulator project to expand those C routines into a complete architectural reference, detailing the internal 15-step micro-engine execution, sign-handling penalties, cycle extremes, and integration into cycle-exact emulation.  
> **Community Acknowledgments:** We gratefully acknowledge Jorge Cwik for his groundbreaking reverse-engineering of Motorola 68000 internal execution and timing dynamics.

This document provides an in-depth breakdown and explanation of the cycle-counting routines for the Motorola 68000 `DIVU` (unsigned 32/16 division) and `DIVS` (signed 32/16 division) instructions, reverse-engineered by Jorge Cwik (author of Pasti).


Running the C routines with the operands below reproduces the listed clock
totals. The phase descriptions interpret the arithmetic and branches in their
tallies. Establishing those times on a physical 68000 would require measuring
an instruction with the same operands and addressing mode. A decoded control
ROM or a trace of the internal control sequence could establish the proposed
phase order.

---

## 1. Architectural Background & Terminology

### 1.1 Micro-Cycles (`mcycles`) vs. Master Clock Cycles
The C code accumulates a timing tally in `mcycles` and uses `return mcycles * 2`
to express it in CPU clocks. Each unit represents two CPU clocks. At 8 MHz,
one CPU clock is 125 ns.

### 1.2 Operand Assumptions
* The routines compute execution time for **register-to-register** division (`DIVU.W Dn, Dm` and `DIVS.W Dn, Dm`).
* If a memory effective address (`<ea>`) mode is used, the effective address calculation and fetch cycles must be added to these baseline totals.
* A return value of `0` marks divide-by-zero (vector 5). Exception-entry timing is outside this tally.

---

## 2. Routine 1: `DIVU` (Unsigned Division)

### 2.1 C Implementation
```c
unsigned getDivu68kCycles( DWORD dividend, WORD divisor)
{
	unsigned mcycles;
	DWORD hdivisor;
	int i;

	if( (WORD) divisor == 0)
		return 0;

	// Overflow
	if( (dividend >> 16) >= divisor)
		return (mcycles = 5) * 2;

	mcycles = 38;
	hdivisor = ((DWORD) divisor) << 16;

	for( i = 0; i < 15; i++)
	{
		DWORD temp;
		temp = dividend;

		dividend <<= 1;

		// If carry from shift
		if( (LONG) temp < 0)
		{
			dividend -= hdivisor;
		}

		else
		{
			mcycles += 2;
			if( dividend >= hdivisor)
			{
				dividend -= hdivisor;
				mcycles--;
			}
		}
	}

	return mcycles * 2;
}
```

### 2.2 Timing Mechanism

For a nonzero divisor, an unsigned quotient fits in 16 bits exactly when
`(dividend >> 16) < divisor`. The routine returns 10 CPU clocks for early
overflow, for example, `65536 / 1`.

For a quotient that fits, the routine starts with 38 `mcycles` and aligns the
divisor with the upper 16 bits of the partial remainder. It then models 15
shift-and-subtract steps. In the phase interpretation, the base tally covers
fixed work such as decode, setup and final quotient and remainder writeback.
The 15 iterations represent the upper 15 quotient bits, with the remaining
bit resolved during finalization.

Each step shifts the partial remainder left one bit. `temp` holds the value
before the shift, so `(LONG)temp < 0` detects the bit shifted out of bit 31.

| Shift result | What the C routine does | Added `mcycles` |
| :--- | :--- | ---: |
| Carry | The full shifted value exceeds any aligned 16-bit divisor. The routine subtracts `hdivisor` unconditionally from the wrapped value. | 0 |
| No carry, shifted value at least `hdivisor` | The trial subtraction succeeds. The routine adds two units and then subtracts one. | 1 |
| No carry, shifted value below `hdivisor` | It keeps the shifted remainder and adds two units. | 2 |

The routine returns 76 CPU clocks for `$FFFE0000 / $FFFF`, with a carry on
all 15 shifts. Its other extreme is 136 clocks for `1 / 2`, with no carry
and no successful trial subtraction on any of the 15 steps.

---

## 3. Routine 2: `DIVS` (Signed Division)

### 3.1 C Implementation
```c
unsigned getDivs68kCycles( LONG dividend, SHORT divisor)
{
	unsigned mcycles;
	unsigned aquot;
	int i;

	if( (SHORT) divisor == 0)
		return 0;

	mcycles = 6;

	if( dividend < 0)
		mcycles++;

	// Check for absolute overflow
	if( ((DWORD) abs( dividend) >> 16) >= (WORD) abs( divisor))
	{
		return (mcycles + 2) * 2;
	}

	// Absolute quotient
	aquot = (DWORD) abs( dividend) / (WORD) abs( divisor);

	mcycles += 55;

	if( divisor >= 0)
	{
		if( dividend >= 0)
			mcycles--;
		else
			mcycles++;
	}

	// Count 15 msbits in absolute of quotient

	for( i = 0; i < 15; i++)
	{
		if( (SHORT) aquot >= 0)
			mcycles++;
		aquot <<= 1;
	}

	return mcycles * 2;
}
```

### 3.2 Timing Mechanism

The routine starts at six `mcycles` and adds one for a negative dividend.
That increment is consistent with a phase that prepares the dividend's
magnitude. If `(|dividend| >> 16) >= |divisor|`, the quotient's magnitude
already exceeds 16 bits. The routine adds two units and returns 16 CPU
clocks for `65536 / 1` or 18 for `-65536 / 1`.

If the magnitude fits, the routine computes the absolute quotient, adds 55
`mcycles`, and adjusts the tally for operand signs. With a positive divisor,
it subtracts one unit for a nonnegative dividend or adds one for a negative
dividend. A negative divisor leaves this part of the tally unchanged. These
branches suggest setup, division and sign correction phases.

The loop then inspects bits 15 through 1 of the absolute quotient. Each
iteration tests bit 15 with `(SHORT)aquot >= 0`, adds one `mcycle` if the bit
is zero, and shifts the next bit into position. A quotient magnitude that fits
in 16 bits can still give a result outside the signed range of −32768 to 32767.
The C routine applies the same tally through that later signed overflow.

| Outcome | Dividend / divisor | CPU clocks returned |
| :--- | :--- | ---: |
| Minimum with a valid signed result | `32766 / 1` | 122 |
| Minimum with later signed overflow | `65534 / 1` | 120 |
| Maximum after the absolute overflow check | `-1 / 2` | 156 |

The first example has a zero in bit 15 and ones in bits 14 through 1. The
second has ones in all 15 tested bits. The third yields a zero quotient and
combines 15 zero bits with the largest sign adjustment.

---

## 4. CPU Clocks Returned by the C Routines

| Feature | `DIVU` (Unsigned) | `DIVS` (Signed) |
| :--- | :--- | :--- |
| **Overflow Detection** | Immediate 16-bit check | Checks absolute values first |
| **Early Overflow Timing** | 10 cycles | 16 cycles (positive dividend), 18 cycles (negative dividend) |
| **Loop Iterations** | 15 iterations | 15 iterations |
| **Loop Metric** | Accumulator carry & remainder vs divisor | Quotient bit pattern (`0` bits add cycle) |
| **Minimum Cycles (Valid Quotient)** | 76 cycles | 122 cycles |
| **Minimum Cycles (Later Signed Overflow)** | — | 120 cycles |
| **Maximum Cycles** | 136 cycles | 156 cycles |

---

## 5. References & Upstream Ground Truth

- **Pasti Project (Jorge Cwik):** [http://pasti.fxatari.com](http://pasti.fxatari.com) — Original home of the Pasti imaging engine and 68000 cycle-accuracy research.
- **Upstream Emulator Implementations:** Jorge Cwik's division algorithms serve as the golden standard adopted by [Hatari](https://hatari.tuxfamily.org/), [WinUAE](https://www.winuae.net/), and [MAME](https://www.mamedev.org/).
- **Architecture Design Specifications:**
  - [CPU Motorola M68000.md](../Design/CPU%20Motorola%20M68000.md): Architectural design document for the living Rust CPU core in this repository.
  - [CPU Micro-Step State Machine.md](../Design/CPU%20Micro-Step%20State%20Machine.md): Micro-step archetype, bus cycles, and execution phases.
- **Living Rust CPU Implementations:**
  - [`crates/cpu/src/instructions/divu.rs`](../../../crates/cpu/src/instructions/divu.rs): Rust implementation of `DIVU` and `calc_divu_internal_clocks()`.
  - [`crates/cpu/src/instructions/divs.rs`](../../../crates/cpu/src/instructions/divs.rs): Rust implementation of `DIVS` and `calc_divs_internal_clocks()`.


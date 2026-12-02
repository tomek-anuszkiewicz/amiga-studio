# GUI behavior and visual review

Apply the shared [egui best practices](egui-best-practices.md) in the assigned
scope. The [GUI specification](../../Obsidian/Amiga/Design/Application/GUI.md)
owns view behavior, appearance and contextual help.

## Appearance and interaction

Inspect the affected layout, contrast, resize behavior, splitters and interactions.
Check the host startup style, default dark palette and live theme switching
where those paths are affected. Compare the same theme, window size, interface
zoom and image scale in each image. Check that the entire Amiga image fits
uniformly at Fit and that fixed scales stay aligned to physical pixels and clip
at the viewport boundary when larger. Check Studio's change highlights, current
instruction, flag badges and breakpoint markers under the applicable palettes.

Headless assertions establish the interactions they exercise. Use actual images
to confirm a layout or resize change. Report automated, visual and unavailable
evidence separately. Findings from an assessment go to the caller for a repair
decision. A selected repair carries the original reproduction into verification.

## Contextual help

Check every inspectable or interactive element in the affected docks, panels
and modal dialogs. Help should identify what the field shows or what the action
does in the current state, including why an unavailable action is disabled when
that reason matters. Verify the actual text and the control that reveals it.

Use a short tooltip for simple controls. For a complex field, use `on_hover_ui`
with a heading, a concise explanation and aligned labels for related values
or bits. Use a grid when the values need columns. Build this layout inside the
hover callback and use static text or prepared values. Keep ordinary drawing
free of tooltip formatting work.

Read the owning specification before writing or reviewing hardware help.

- For CPU registers, explain widths, applicable addressing forms and byte,
  word or long access rules, signed interpretations where shown, and active
  A7 selection and supervisor restrictions. Distinguish the instruction address
  from the model's prefetch cursor. Explain their relationship at a full
  prefetch boundary.
  [CPU registers](../../Obsidian/Amiga/Design/CPU%20Motorola%20M68000.md#programmer-visible-state)
  · [Instruction stream and prefetch](../../Obsidian/Amiga/Design/CPU%20Motorola%20M68000.md#instruction-stream-and-prefetch)
- For the status register, explain the trace and supervisor bits, interrupt mask,
  and X, N, Z, V and C. Describe when the relevant instruction sets or clears
  each condition and how conditional execution uses it.
  [Status register](../../Obsidian/Amiga/Design/CPU%20Motorola%20M68000.md#status-register)
- For microcode and bus fields, explain each modeled transfer phase, staged
  source and destination addresses where the operation uses them, and how Agnus
  contention can delay access. Keep model phase descriptions within the evidence
  for the CPU callbacks and describe silicon edges only when supported.
  [Bus transfer and contention](../../Obsidian/Amiga/Design/CPU%20Micro-Step%20State%20Machine.md#bus-transfer-and-contention)
  · [MemoryBus](../../Obsidian/Amiga/Design/MemoryBus.md#a-cpu-access-through-the-router)
- For memory, identify Chip RAM, Slow RAM, expansion Fast RAM, CIA and custom
  register space and Kickstart ROM as applicable. Explain what each watchpoint
  access choice selects and report the current stop limitations.
  [Memory map](../../Obsidian/Amiga/Design/Physical%20Memory.md#installed-storage-and-address-decoding)
  · [Watchpoints](../../Obsidian/Amiga/Design/Application/Debugger.md#stopping-at-a-location)
- For execution and history, state the actual unit, stop conditions, recorded
  range and shortcut where applicable. Step Frame advances one completed video
  field, even in interlace, subject to an earlier enabled matching breakpoint
  or CPU halt. Describe history movement using its recorded positions.
  [Execution controls](../../Obsidian/Amiga/Design/Application/Debugger.md#controlling-execution)
  · [Earlier execution](../../Obsidian/Amiga/Design/Application/Debugger.md#following-earlier-execution)

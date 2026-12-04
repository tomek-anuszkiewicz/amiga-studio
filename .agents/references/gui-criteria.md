# GUI behavior and visual review

Use this checklist to review how the affected views look, respond to input and
explain their controls. Follow the [GUI specification](../../Obsidian/Amiga/Design/Application/GUI.md)
for the expected behavior and the [egui best practices](egui-best-practices.md)
for implementation.

## Appearance and interaction

- Check the layout and contrast. Resize the window, drag the affected dividers
  between panels and try the affected controls.
- If the change affects themes, check that the GUI uses the host style at
  startup under the default setting, offers dark as the default palette and
  updates the colors when the user switches palettes while the GUI is open.
- When you compare screenshots, match the theme, window size, interface zoom
  and Amiga image scale. With **Fit (smooth)**, check that the whole Amiga
  image fits and keeps its proportions. At fixed scales, check that the image
  aligns with the screen's physical pixels and that the display area clips any
  part of the image that extends beyond it.
- In Developer Studio, check the highlights for changed register and memory
  values, the current instruction, the flag badges and the breakpoint markers
  in each palette where the highlights or markers should appear.

Use screenshots to confirm layout and resize changes. Report what the automated
tests established about the interactions they exercised, what the screenshots
showed and which results or observations you could not obtain. Send findings
to the caller to decide whether to repair them. When verifying an approved repair, repeat the
steps that originally reproduced the problem.

## Contextual help

Hover over every element the user can inspect or interact with in the affected
docks, panels and modal dialogs. Check that each element reveals the right help
and that the text explains what the field shows or what the action does in the
current state. When the reason matters, check that the help explains why the
action is disabled.

Use a short tooltip for a simple control. For a complex field, give the tooltip
a heading, a short explanation and aligned labels for related values or bits.
Use a grid if the values need columns. Build and format the tooltip only in
the hover callback (`on_hover_ui`), using static text or values prepared in
advance.

Read the linked specifications for a hardware field before writing or reviewing
its help.

- For [CPU registers](../../Obsidian/Amiga/Design/CPU%20Motorola%20M68000.md#programmer-visible-state),
  explain how wide each register is, which addressing forms apply and how byte,
  word and long accesses work. Explain signed values where the GUI shows them,
  which stack pointer A7 selects and what requires supervisor mode. Explain that the instruction address marks the start of the instruction
  and that the emulator's prefetch cursor tracks where it reads ahead in the
  instruction stream. Use the
  [instruction stream and prefetch specification](../../Obsidian/Amiga/Design/CPU%20Motorola%20M68000.md#instruction-stream-and-prefetch)
  to explain how the two addresses relate at an instruction boundary with a full
  prefetch queue.
- For the [status register](../../Obsidian/Amiga/Design/CPU%20Motorola%20M68000.md#status-register),
  explain the trace bit, supervisor bit, interrupt mask and the X, N, Z, V and C
  flags. Describe when the relevant instruction sets or clears each flag and
  how instructions use the flags to test conditions.
- For microcode and bus fields, explain what the emulator does in each
  [bus transfer phase](../../Obsidian/Amiga/Design/CPU%20Micro-Step%20State%20Machine.md#bus-transfer-and-contention)
  and which source and destination addresses it holds in phases that use them.
  Explain how a [CPU access can wait](../../Obsidian/Amiga/Design/MemoryBus.md#a-cpu-access-through-the-router)
  when Agnus assigns the memory slot to DMA. Base the phase descriptions on
  what the emulator's CPU callbacks show.
  Describe the timing of physical chip signals only when hardware manuals or
  physical measurements establish it.
- Use the [memory map](../../Obsidian/Amiga/Design/Physical%20Memory.md#installed-storage-and-address-decoding)
  to identify Chip RAM, Slow RAM, expansion Fast RAM, CIA and custom chip register
  space, and Kickstart ROM wherever they apply.
  For [watchpoints](../../Obsidian/Amiga/Design/Application/Debugger.md#stopping-at-a-location),
  explain which memory accesses each option selects and state the current limits
  on stopping execution when a watchpoint matches.
- For [execution](../../Obsidian/Amiga/Design/Application/Debugger.md#controlling-execution)
  and [history controls](../../Obsidian/Amiga/Design/Application/Debugger.md#following-earlier-execution),
  explain what one step advances, what can stop execution, which part of
  execution the history covers and which shortcut invokes the control if it
  has one. **Step Frame** runs to the end of one
  video field. In interlace, one field is half of the two-field picture. An
  enabled breakpoint that matches or a CPU halt can stop the step earlier.
  Describe moving backward and forward in terms of the positions the debugger
  recorded.

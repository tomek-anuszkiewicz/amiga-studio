# Developer Studio guide

In Developer Studio, choose **Pause** if the machine is running. Once
it stops, you can inspect the machine, step through an instruction or
choose where execution should stop next. From Game View in the desktop
app or the standard browser app, press `F12` to open Studio.

## Inspect registers and memory

- In **CPU Registers** on the left, check **PC**, the program counter. It gives the address of the current instruction. **Current PC** in **Disassembly** takes you to that instruction.
- In the **Memory Hex Editor** on the right, enter a hexadecimal **Address** and click outside the field. Read the bytes in the grid and the character view beside it.
- Hover over a register name or flag to see what it represents.

While the machine runs, the inspectors show the last stopped values.
**Pause** finishes the current video field and refreshes the inspectors.
The Amiga display stays live while execution runs.

## Step through execution

- Choose **Step Inst** (`F10`) to execute the current CPU instruction, even at a breakpoint. Check the program counter and register values afterward.
- Choose **Step CCK** (`F11`) to advance one Color Clock, a small unit of Amiga time. Open the **Microcode Inspector** with `F8` to see progress within the instruction.
- Choose **Step Line** to advance to the next video line. **Pause** cancels a line step in progress.
- Choose **Step Frame** (`Shift+F11`) to advance to the next video field boundary. In interlace, each step reaches one of the two fields that make up a complete image.

A matching breakpoint or a CPU halt can end a line or frame step
early. If an Amiga program issues RESET during Run or a line or frame step,
the current execution slice ends and capture and held controls are released.
While the CPU shows **STOPPED**, it is waiting for an interrupt. **Run**
and **Step Frame** still advance the video and the rest of the machine.

## Stop at a breakpoint

1. Under **PC Breakpoints**, open **Add New PC Breakpoint**. Enter the hexadecimal address of an instruction your program will reach in **PC ($)**. For a register condition, check **Attach Condition (Register)** and set the comparison. Choose **Add PC Breakpoint**.
2. Check that the address appears under **PC Breakpoints** with its checkbox selected.
3. Choose **Run**. When the enabled breakpoint matches, Studio pauses before that instruction. Check the highlighted instruction and its address in **PC**, then inspect registers or memory.

If the instruction is already visible in **Disassembly**, you can set a
breakpoint by clicking the empty circle beside it. **Jump** changes the
program counter and the next instruction the CPU will execute.
Clear the checkbox next to a breakpoint to disable it, or use **×** to
remove it. Memory watchpoints highlight configured address ranges.
Stopping execution on a watchpoint is still pending.

## Switch views or keep a snapshot

Choose **Game View** or press `F12` to change views. The outgoing view
normally finishes the current video field if execution is running. It
cancels a line step in progress. A breakpoint in Studio, a CPU halt or a
RESET issued by the Amiga program can end the wait early. The destination
opens paused. Choose **Run** in Studio or **Resume** in Game View to continue.

Choose **Export state file…** to save a snapshot to a file
(`Ctrl+S` or `Command+S` on macOS). For the media you need to open a save
later, see the save and load section of Game View Help.

## Review earlier execution

Choose **Rec: OFF** (`Alt+T`) to enable CPU history, then step a few times.
Use **Rewind** (`Shift+F10`) to inspect an earlier recorded CPU state and
**Live Head** to return to the latest state. Memory and the rest of the machine keep
their current state while you browse. The execution trace records explicit
steps. During continuous **Run**, there are no new trace or history entries.

Drag the divider below the history controls to change the height of the Amiga
display. In the four-column layout, the divider sits above **Execution Trace
Log**. In the three-column layout, it sits above **Disassembly**. To find the
trace there, scroll down in the right panel's tools past **Breakpoints &
Watchpoints**.

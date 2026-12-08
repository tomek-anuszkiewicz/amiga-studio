# Developer Studio guide

In the native **Library**, select a game and choose **Start game**. To add
a game first, open **Help** in the Library. In Game View, press `F12` to open
Developer Studio. To switch views with a controller,
choose **Open developer view** for a button under **Controller shortcuts**
in **Configurations** and save the profile.
The application pauses the same machine as it switches views. Once Studio
opens, you can inspect the machine, step through an instruction or choose
where execution should stop next.

## Inspect registers and memory

- In **CPU Registers** on the left, check **PC**, the program counter. It gives the address of the current instruction. **Current PC** in **Disassembly** takes you to that instruction.
- In the **Memory Hex Editor** on the right, enter a hexadecimal **Address** and click outside the field. Read the bytes in the grid and the character view beside it.
- Hover over a register name or flag to see what it represents.

While the machine runs, the Amiga display stays live and the inspectors show
values from the last stop. Choose **Pause** to finish the current video field
and refresh the inspectors.

## Step through execution

- Choose **Step Inst** (`F10`) to execute the current CPU instruction, even at a breakpoint. Check the program counter and register values afterward.
- Choose **Step CCK** (`F11`) to advance one Color Clock, a small unit of Amiga time. Open the **Microcode Inspector** with `F8` to see progress within the instruction.
- Choose **Step Line** to advance to the next video line. **Pause** cancels a line step in progress.
- Choose **Step Frame** (`Shift+F11`) to advance to the next video field boundary. In interlace, each step reaches one of the two fields that make up a complete image.

A matching breakpoint or a CPU halt can end a line or frame step
early. If the Amiga program executes the 68000 `RESET` instruction during
**Run** or a line or frame step, the custom chips and peripherals reset.
The CPU continues from its current instruction stream and RAM is preserved.
The Studio ends the current execution slice, releases mouse capture and clears
held controls.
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
The debugger continues running when the Amiga accesses a watched address.

## Save and load progress

During a Library game, press `F6` to **Quick save**. This updates the game's
quick slot after the save succeeds. Press `F9` to **Quick load** that slot.
A successful load opens Game View. Play resumes unless you paused the machine
manually, in which case choose **Resume**. Change either key in
**Configurations** under **Emulator shortcuts**.

## Switch views

Choose **Game View** or press `F12` to change views. If the machine is running,
the current view normally waits for the video field to finish. A breakpoint
in Studio, a CPU halt or a RESET issued by the Amiga program can end the wait
early. Switching views cancels any line step in progress. The new view opens
paused. Choose **Run** in Studio or **Resume** in Game View to continue.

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

# Developer Studio guide

In the **Library**, use **Add game** if needed, then select the game and choose
**Start game**. Press `F12` to switch between Game View and Developer Studio.
In Studio, you can also choose **Game View** to return.

Both views use the same emulated machine. A switch opens the new view paused.
During a run or frame step, the current view normally waits for the video field
to finish. A matching breakpoint in Studio, a CPU halt or an Amiga program's
`RESET` instruction can end the wait early. Switching cancels a line step in
progress. Choose **Run** in Studio or **Resume** in Game View to continue.

## Inspect registers and memory

- In **CPU Registers** on the left, **PC** is the program counter. It holds
  the current instruction's address. Choose **Current PC** in **Disassembly**
  to find that instruction. Hover over a register or flag for its meaning.
- In the **Memory Hex Editor** on the right, enter a hexadecimal **Address**
  and click outside the field to see the bytes and their characters.

During a run, the Amiga display stays live and the inspectors show values from
the last stop. Choose **Pause** (`F5` by default) to refresh the inspectors when
the machine stops at the field boundary.

## Step through execution

Use the step controls while the machine is paused.

- Choose **Step Inst** (`F10`) to execute the current CPU instruction, even at
  a breakpoint.
- Choose **Step CCK** (`F11`) to advance one Color Clock, a small unit of Amiga
  time. Open the **Microcode Inspector** with `F8` to see progress within the
  instruction.
- Choose **Step Line** to advance to the next video line. **Pause** cancels a
  line step in progress.
- Choose **Step Frame** (`Shift+F11`) to complete the current video field.
  In interlaced video, two fields make up the full picture.

A matching breakpoint or CPU halt can interrupt either video step. If the Amiga
program executes `RESET` during a run or video step, it resets the custom chips
and peripherals while preserving RAM and the CPU's place in the program.
Studio ends the current burst of execution, releases the mouse and clears held
controls.

**STOPPED** means the CPU is waiting for an interrupt. **Run** and the line and
frame steps still advance video and the rest of the machine.

## Stop at a breakpoint

Click the empty circle beside an instruction in **Disassembly**, or open
**Add New PC Breakpoint** under **PC Breakpoints** and enter its hexadecimal
address in **PC ($)**. To stop only when a register matches a condition, select
**Attach Condition (Register)** and set the comparison. Choose
**Add PC Breakpoint** to finish.

Choose **Run**. When an enabled breakpoint matches, Studio pauses before the
highlighted instruction. Clear its checkbox to disable it or use **×** to
remove it. In **Disassembly**, **Jump** changes the next instruction the CPU
will execute. Memory watchpoints highlight address ranges and let execution
continue when the Amiga accesses them.

## Save and load progress

While a Library game is open in Developer Studio, press `F6` to **Quick save**
to the game's quick slot or `F9` to **Quick load** it. A successful load returns
you to Game View. If you explicitly paused the machine, it stays paused until
you choose **Resume**. Otherwise, play resumes automatically. Change the
default keys for these actions in **Configurations** under **Emulator shortcuts**.

## Review earlier execution

Choose **Rec: OFF** (`Alt+T`) to enable CPU history, then step a few times.
Use **Rewind** (`Shift+F10`) to inspect the previous recorded CPU state and
**Live Head** to return to the live CPU state. Memory and the rest of the
machine stay as they are while you browse. The execution trace and CPU history
collect entries only during explicit steps.

Drag the divider below the history controls to resize the Amiga display. In a
wide window, the divider sits above **Execution Trace Log**. In a narrower
window, it sits above **Disassembly**. To find the trace there, scroll down in
the right panel's tools past **Breakpoints & Watchpoints**.

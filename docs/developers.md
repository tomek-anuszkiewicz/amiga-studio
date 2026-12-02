# Getting Oriented as a Developer

Start here to run the emulator, find its main components or investigate a change.
Each section points to detailed setup procedures, command options or subsystem
requirements. See the [tool guide](../tools/README.md) for developer commands
and the [reading guide](README.md) for the wider documentation.

## Build and Run

To export players with Docker, follow the
[build and launch instructions](../README.md#run-the-emulator).

### Desktop application

The native emulator builds from a Rust workspace. You can build and launch it
without external test collections, hardware manuals or a running knowledge
database. Run the following command from the repository root.

```powershell
cargo run --release -p gui
```

The GUI provides the emulator display and Developer Studio. See the
[debugger guide](debugger.md) for execution controls and inspection tools.

### WebAssembly in a browser

With Python and Rustup on `PATH`, run these commands once from the repository
root to install Trunk and the nightly Rust components for WebAssembly.

```powershell
cargo install --locked trunk
rustup toolchain install nightly --component rust-src --target wasm32-unknown-unknown
```

From the repository root, build and serve the optimized browser application.

```powershell
python tools/web.py serve
```

Open the local address printed by Trunk after the build completes. The launcher
sets up the build and server for the emulator's shared WebAssembly memory.
Press Ctrl+C in the terminal to stop the server. For build-only instructions,
see the [environment setup reference](../.agents/references/developer-setup.md#webassembly-browser-canvas-trunk).

### Reuse Windows compiler results

Reusing libraries compiled in another worktree can shorten the first release
build in a new checkout.
Download [sccache 0.20.1](https://github.com/mozilla/sccache/releases/tag/v0.20.1)
for Windows MSVC and put `sccache.exe` on `PATH`. Run
`./tools/update-sccache.ps1` in PowerShell 7.2 or later from the checkout.
For a direct build, use `cargo --config "build.rustc-wrapper=''" build`.

### Docker Linux runtime

The Docker build targets Debian 13 x64. The build log under `linux-build`
records the compiler and development package versions, ELF loader, shared
libraries and glibc symbol requirements. A dependency check in the builder
allows the Linux files into the export. If the attempt fails, the build reports
the reason and can still export the required Windows and browser files.
Use `--progress=plain` to see its output. To retry the Linux stage, add
`--no-cache-filter linux-build` to the build command and use a fresh export
destination.

The exported x86-64 executable passed a shared library resolution check in a
headless Debian 13.8 container. It uses the `/lib64/ld-linux-x86-64.so.2`
loader and directly links to libraries supplied by `libc6`, `libgcc-s1`, and
`libudev1`. A native Linux desktop launch and file picker check are still pending.

Use a graphical desktop with system graphics drivers for the player. On Debian,
Vulkan uses `libvulkan1` and a driver for the installed GPU, such as
`mesa-vulkan-drivers`. OpenGL uses `libegl1` or `libgl1` and a matching driver,
such as `libgl1-mesa-dri`. Wayland uses `libwayland-client0` and `libxkbcommon0`.
X11 uses `libx11-6` and `libxkbcommon-x11-0`. The file picker uses the desktop
D-Bus session, `xdg-desktop-portal` and a file chooser backend for your desktop,
such as `xdg-desktop-portal-gtk`.

## Find the Part You Want to Understand

The architecture overview explains the clock model and how the CPU, memory bus
and custom chips work together. [Architecture overview](architecture.md)

The table shows where to start in the Rust workspace under [crates/](../crates/).

| Area | Starting point |
| --- | --- |
| 68000 instruction execution | [cpu](../crates/cpu/) |
| Memory mapping and access | [memory_bus](../crates/memory_bus/) |
| Machine scheduling and chip coordination | [machine_loop](../crates/machine_loop/) |
| Custom chips and peripherals | Their individual crates and the [design index](../Obsidian/Amiga/Design/General%20Architecture.md) |
| Execution inspection and frontend | [debugger](../crates/debugger/) and [gui](../crates/gui/) |
| External CPU vectors and diagnostic workloads | [test_runner](../crates/test_runner/) |

Trace the behavior through the components involved. For a CPU memory access,
start with the CPU's instruction state, then follow address decoding and check
whether the bus is available. For a display issue, also inspect DMA scheduling
and the video chip. The cause can be in a different component from the one
where you see the symptom.

## Use Specifications and References

Project specifications under
[Obsidian/Amiga/Design](../Obsidian/Amiga/Design/General%20Architecture.md) describe
subsystem responsibilities and timing contracts. Imported hardware manuals live
under `Obsidian/Amiga/Reference/`, while reference emulator sources and generated
instruction vectors live under `ref_src/`. Large external collections are provisioned
separately and may be absent in a fresh checkout.

A project specification defines the intended model. Use hardware manuals and
silicon traces as evidence for the model. A reference emulator gives you another
implementation to inspect. If the sources disagree, investigate before changing
code or expected results.

<a id="processing-raw-documents-into-markdown"></a>
Reference conversion prepares searchable Markdown and assets from raw PDF and
HTML sources. It belongs to initial knowledge-base setup. See the
[bootstrap instructions](../tools/bootstrap/AGENTS.md), the
[PDF converter](../tools/bootstrap/pdf-to-markdown/README.md), the
[HTML converter](../tools/bootstrap/html-to-markdown/README.md), and the
[book review workflow](../tools/bootstrap/book-to-markdown/README.md).
The [documentation bootstrap sequence](../tools/bootstrap/book-to-markdown/README.md#documentation-bootstrap-from-an-accepted-bookjson)
starts from an accepted `book.json` and matching PDF, then reviews, publishes,
and indexes the Markdown. Preparing and committing recipes for all four manuals
remains in the [roadmap](../ROADMAP.md#step-11-four-manual-pdf-to-book-json-conversion).

## Navigate with RAG and Graphify

RAG searches hardware and project documentation. Graphify follows symbols, calls
and dependencies in source code. In Graphify, select the `project` graph for our
code and allowed documents or `reference` for imported source code. Bootstrap
creates or refreshes both graphs. When creating a worktree, the tool copies the
existing graph directories from the primary checkout. Either RAG or Graphify can
help you find where a write takes effect or which tests attempt a blocked bus
access. Check the answers against the relevant source and evidence.

For setup and commands, use the
[RAG reference](../.agents/references/developer-setup.md#5-domain-hardware-knowledge-local-vector-rag-amiga-rag)
and [graph query skill](../.agents/skills/TA-Graphify-query/SKILL.md). These services are useful
for investigation, but they are not prerequisites for running the emulator.

## Make and Evaluate a Change

Start with a specific behavior. Reproduce it and identify the component that owns
it. The testing overview explains the available evidence and its limits.
[Testing overview](testing.md)

Run this command for the ordinary test profile used in Verify Master.

```powershell
python tools/verify/verify.py commit --no-coverage
```

The command checks the working tree and reports results. Bare `commit` includes
coverage for the same Rust test population. Commit creation is a separate
action. For the procedure and focused test commands, see
[tools/verify/README.md](../tools/verify/README.md).

If you work through an agent, see how to frame the task, review the result and
request a commit. [Working with an AI Agent](ai_agents.md)

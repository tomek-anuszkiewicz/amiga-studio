# Getting Oriented as a Developer

Use this guide to build the emulator, find the component responsible for a behavior
or ask an agent to make a change. Find project utilities in the
[tools guide](../tools/README.md) and the player guides and architecture in the
[documentation index](README.md).

Install Nextest before running ordinary Rust tests. The
[development setup](../.agents/references/developer-setup.md#1-build--run)
lists the minimum version and installation commands.
[Testing overview](testing.md)

## Build and Run

### Native application

Windows MSVC is the supported native target. To build the release, install
Python 3.11 or later, the Visual Studio C++ Build Tools with a Windows SDK, and
a Rust toolchain. From the repository root, build and start Studio.

```powershell
python tools/app.py native run
```

Use `python tools/app.py native build` to print the path of the compiled
executable. Ordinary release builds have link-time optimization (LTO) and
profile-guided optimization (PGO) off. Cargo checks the current build inputs
on each invocation and skips recompilation while the inputs are compatible.
The command returns a verified executable snapshot under
`.agent/tmp/application-builds/native/snapshots/<executable SHA-256>/`.
Open the returned executable directly
to start Studio without a console window. The build record printed to
standard error identifies the source, compiler settings and executable digest.

Use `python tools/app.py native build --test-support` to build the executable
used by the Native application end-to-end tests. Opening this executable
directly starts Studio at normal playback speed. Test drivers select their
controls with explicit startup arguments.

Use `--profile dev` with either command for a debug build.
Pass application arguments after `--`, as in
`python tools/app.py native run -- --dev` to open Developer Studio
directly. See the [debugger guide](debugger.md) for its controls.

### Native Final

Select Native Final with `python tools/app.py native build --final` or
`python tools/app.py native run --final`. Both require Windows MSVC and a
release profile. Each invocation builds instrumented workloads with fat LTO,
collects and merges their execution counters, and uses the merged data to
optimize the Studio executable. The run command opens the executable produced
by that invocation.

Install the LLVM tools for the selected Rust toolchain with
`rustup component add llvm-tools-preview`. From the repository root, run
`./tools/bootstrap/bootstrap.ps1 -Assembler` to install the pinned
`m68k-asm` v2.11.0 where the CPU benchmark looks for it. Place an authorized
Kickstart 1.3 ROM at `tests/kickstarts/kickstart-1.3.rom`. The trainer verifies
the ROM against the fixture manifest, prepares the benchmark guest programs
and disk fixtures, and opens Native Game on an interactive desktop. Keep the
desktop available to the trainer until its Game workloads finish.
[Assembler manifest](../tools/bootstrap/assembler-manifest.json) ·
[Kickstart manifest](../tests/kickstarts/manifest.json) ·
[FPS prerequisites](../tests/fps/README.md#prepare-the-host)

The build keeps the counters, merged profile and training receipt in ignored
output. If training or final compilation fails, the command reports the
failure and its output location.

### WebAssembly in a browser

With Python and Rustup on `PATH`, run these commands once from the repository
root to install Trunk and the nightly Rust components for WebAssembly.

```powershell
cargo install --locked trunk
rustup toolchain install nightly --component rust-src --target wasm32-unknown-unknown
```

From the repository root, build and serve the optimized browser Player. The
default build packages Disk Patrol from the
[demo Library](../tests/browser_demo/library).

```powershell
python tools/app.py browser run
```

The run command prepares a game package and serves it. Add `--final`
to build or run with fat LTO. Both Browser modes keep PGO off. Open the
printed address after the build completes. The local server supplies the
isolation headers for the machine worker. Press Ctrl+C to stop it. Run the
command again after changing the game assets or source.
Use `--port` to choose a loopback port and `--output` to choose the completed
site directory. The default destination is `.agent/tmp/web-dist`.

The Player bases live under `.agent/tmp/application-builds/browser/`, with
separate directories for ordinary, Final and verification builds. Cargo
checks the contents of the Player's source files. If the compiled Wasm and Trunk's inputs
match a saved base, the command verifies the saved files and uses them to
package the game. Both `browser build` and `browser run` rebuild the base
when it is unavailable. The completed site's `.amiga-web-build` record
identifies the base, the served Wasm, the game and its media. These records
match across repeated builds from the same inputs. Commands report whether
they reused the base. To record preparation times for a Library game, pass its
directory and a receipt path to
`python tools/web.py build "path/to/library/game" --receipt "path/to/receipt.json"`.
Choose a receipt path outside the site directory.

Changing the port changes the browser origin, which the browser identifies
by the URL scheme, host and port. The Player stores progress separately for
each game, browser profile and origin. When the original address is available
again, serve the same game there and open it in the same browser profile to
find your earlier progress.

Pass the native Library game's directory to build its package. It contains
`game.json`, with `configurations.json` in its parent Library. The builder
validates the game and reads the selected configuration, Kickstart and
other declared assets before adding them to the compiled Wasm. It fails
the request if any declared input is broken.

```powershell
python tools/app.py browser build "../Amiga Library/My Game" --output ./dist/my-game
```

Rebuilding the same Library entry preserves its game ID. A player opening
the rebuild on the same origin in the same browser profile can find their
existing progress. Changes to the Kickstart, hardware configuration or
packaged disks can affect whether that progress restores. Use **Add game**
to create a new Library entry and build from its directory when you want
separate progress, including when you publish at the same URL.

### Rebuild the Disk Patrol guest

The browser demo boots the project's small 68000 program from the synthetic
ROM. The first 160 bytes of sector zero in the ADF hold the colors for the
16-by-10 board, in row order. Changing one of those bytes changes that tile
after a fresh boot with the same ROM.

When modifying the guest, use the project's pinned assembler to regenerate
`tests/browser_demo/source/rom/disk_patrol.bin` from
[`tests/browser_demo/source/rom/disk_patrol.as`](../tests/browser_demo/source/rom/disk_patrol.as).
From the repository root, assemble the program and run the ROM builder to
regenerate the 256 KiB ROM and update its Library checksum. The ADF builder
runs independently and regenerates the 880 KiB board disk. The PowerShell
commands below use the repository-installed Windows executable. On Linux
and macOS, use the executable printed by the assembler setup for your platform.
[Assembler setup](../tests/fps/README.md#rebuild-the-guest-fixtures)

```powershell
$assembler = 'tools/m68k-asm/x86_64-pc-windows-msvc/m68k-asm.exe'
& $assembler tests/browser_demo/source/rom/disk_patrol.as --origin 0xfc0100 -o tests/browser_demo/source/rom/disk_patrol.bin
if ($LASTEXITCODE -ne 0) { throw 'Disk Patrol assembly failed.' }
python tests/browser_demo/source/rom/build_rom.py
python tests/browser_demo/source/disk/build_adf.py
```

Ordinary browser builds use the checked-in ROM and ADF from the demo Library.

### Reuse Windows compiler results

The compiler cache can reuse library builds from another worktree. Windows
MSVC builds that train or apply a compiler profile invoke the compiler
directly.
Download [sccache 0.20.1](https://github.com/mozilla/sccache/releases/tag/v0.20.1)
for Windows MSVC and put `sccache.exe` on `PATH`. Run
`./tools/worktree/update-sccache.ps1` in PowerShell 7.2 or later from the checkout.
To bypass the cache in an ordinary Cargo build, use `cargo --config "build.rustc-wrapper=''" build`.

## Find the Part You Want to Understand

The [architecture overview](architecture.md) explains the clock model and how
the CPU, memory bus and custom chips work together.

The table shows where to start in the Rust workspace under [crates/](../crates/).

| Area | Starting point |
| --- | --- |
| 68000 instruction execution | [cpu](../crates/cpu/) |
| Memory mapping and access | [memory_bus](../crates/memory_bus/) |
| Machine scheduling and chip coordination | [machine_loop](../crates/machine_loop/) |
| Custom chips and peripherals | Their individual crates and the [design index](../Obsidian/Amiga/Design/General%20Architecture.md) |
| Execution inspection and frontend | [debugger](../crates/debugger/) and [gui](../crates/gui/) |
| External CPU vectors and diagnostic workloads | [cpu_tests](../crates/cpu_tests/) |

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

A project specification defines the intended model. Check it against hardware
manuals and silicon traces. A reference emulator gives you another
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
and dependencies in source code. Select the Graphify `project` graph for our
source code and package manifests or `reference` for imported source code.
Search project documentation in Obsidian or the Amiga RAG. Run
`./tools/bootstrap/bootstrap.ps1 -Graphify` from the repository root to
create or refresh both graphs. `-All` includes that operation along with
the other Bootstrap stages. When creating a worktree, the tool copies the
existing graph directories from the primary checkout. Either RAG or Graphify can
help you find where a write takes effect or which tests attempt a blocked bus
access. Check the answers against the relevant code, specifications and test
results.

For setup and commands, use the
[RAG reference](../.agents/references/developer-setup.md#5-domain-hardware-knowledge-local-vector-rag-amiga-rag)
and [graph query skill](../.agents/skills/TA-Graphify-query/SKILL.md). These services are useful
for investigation, but they are not prerequisites for running the emulator.

## Make and Evaluate a Change

Describe what you do, what the app does and what you expect to see. Include
the platform and any settings needed to reproduce the behavior. For example,
you could ask an agent the following.

> In a narrow native app window, I have to scroll to reach the Game View disk
> selector. Find where the controls are laid out and propose a change that
> keeps the selector reachable. Include how you would check the new layout
> before we implement it.

The [agent guide](ai_agents.md) explains how to request implementation and
review the result. The [verification overview](testing.md) explains what the
checks establish.

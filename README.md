# Amiga 500 Cycle-Exact Emulator in Rust

A cycle-exact, high-performance emulator for the **Commodore Amiga 500** (OCS).
Windows MSVC is the supported native build target for Game View and Developer
Studio. The WebAssembly build runs **Amiga 500 Player** in the browser.

The project focuses on playing games from floppy disk (`DF0:`, `.adf`). Hard
drives and larger expansions are outside its scope. The project grew through
human–AI pair programming and discussion of architectural choices.
[How This Emulator Was Written](docs/how_this_emulator_was_written.md)
describes how the human guided development without writing code and how
the test harness evolved.

## Find the guide for your task

| Task | Browser Player | Desktop app |
| --- | --- | --- |
| Play and change disks | [Playing in your browser](docs/player-browser.md) | [Playing on desktop](docs/player.md) |
| Edit controls | [Controls](docs/configurations-browser.md) | [Configurations](docs/configurations.md#set-up-input-bindings) |
| Find starts and saves | [Game & saves](docs/game-library-browser.md) | [Game Library](docs/game-library.md#manage-saved-progress) |

- Add a desktop game in the [Game Library](docs/game-library.md#add-or-edit-a-game) and set up Kickstart and hardware in [Configurations](docs/configurations.md).
- Inspect registers or set breakpoints in the native app's [Developer Studio](docs/debugger.md).
- Follow the [developer orientation](docs/developers.md) to build or change the
  emulator and the [verification overview](docs/testing.md) to check the result.

Open **Help** in Game View, in the controls editor or on the screen with
saved progress. Developer Studio also offers Help.
See the [documentation index](docs/README.md) for architecture and project
references.

---

## Hardware Configurations Supported

The **Hardware** selector offers three presets.

- **A500 512 KB** has 512 KB Chip RAM, like the early stock model without memory
  expansion.
- **A500 1 MB** (default) has 512 KB Chip RAM and 512 KB Slow RAM.
- **A500 5 MB** has 512 KB Chip RAM, 512 KB Slow RAM and 4 MB Fast RAM. The extra
  memory can support productivity software, multitasking in Workbench or
  demanding demos.

---

## Current Status

The emulator is under active development. On Windows, the native app can boot
Workbench 1.3 with Kickstart 1.3 and run *Cadaver: The Last Supper* from an ADF
floppy disk image.

![Workbench 1.3 desktop with the Workbench disk window, Utilities drawer, and analog Clock open](docs/images/workbench-1.3.png)

*Workbench 1.3 after booting from ADF, with Utilities and Clock open.*

![Isometric view of the Entrance Hall in Cadaver: The Last Supper](docs/images/cadaver-the-last-supper.png)

*Cadaver: The Last Supper running from ADF, in the Entrance Hall on Day 1.*

The [development roadmap](ROADMAP.md) tracks the remaining implementation work.

## Run the Emulator

Run these commands from the repository root.

### Create and play a Library game in the native app

For the Windows MSVC release, install Python 3.11 or later, the MSVC build tools
and a Rust toolchain.
[Native developer setup](docs/developers.md#native-application)

Build and open the app.

```text
python tools/app.py native run
```

If you only need the executable, use this command to build it and print its
path.

```text
python tools/app.py native build
```

Add `--final` to either command for Native Final. It builds with fat link-time
optimization and trains a fresh profile before compiling Studio. This requires
Windows MSVC, the matching LLVM tools, the pinned assembler, an authorized
Kickstart 1.3 ROM and an interactive desktop.
[Native Final setup](docs/developers.md#native-final)

1. Open **Configurations**, choose a Library directory and add your Kickstart.
   Assign the ROM to a configuration, set the hardware and controls, then choose
   **Save**.
2. Open **Library** and choose **Add game**. Select the configuration and add a
   bootable ADF or a disk from an unencrypted ZIP or 7z archive. Assign it to
   **DF0** under **Startup disks** and choose **Save game**.
3. Select the game and choose **Start game**. Check that the game boots with the
   disk and controls you chose. To give players a named starting point, save
   your position, choose **Add to start states** and give the position a name.

[Game Library](docs/game-library.md) · [Configurations](docs/configurations.md)

<a id="play-the-browser-demo-locally"></a>
<a id="build-your-library-game-for-the-browser"></a>

### Play your Library game in a browser

Install Python 3.11 or later and Rustup. Run these setup commands before your
first browser build. [Browser developer setup](docs/developers.md#webassembly-in-a-browser)

```text
cargo install --locked trunk
rustup toolchain install nightly --component rust-src --target wasm32-unknown-unknown
```

Pass the game directory containing `game.json`. Its parent Library directory
supplies the configuration and Kickstart. Quote the game path if it contains
spaces.

```text
python tools/app.py browser run "../Amiga Library/My Game" --output ./dist/my-game-local
```

The command builds the site and starts a local server. Open the address it
prints, usually [http://127.0.0.1:8080/](http://127.0.0.1:8080/). Press Ctrl+C in
the terminal to stop the server. To build the site and print its path without
serving it, use `browser build` in place of `browser run`. If you omit
`--output`, the site goes to `.agent/tmp/web-dist`.

Add `--final` to Browser build or run for fat link-time optimization.
If you omit the game directory, the build packages **Disk Patrol**.
[Demo Library](tests/browser_demo/library)

The completed site contains `index.html`, `index.js`, `index.wasm` and the files
needed by the loader and worker. The game package supplies its Kickstart,
disks, controls and named start states. When a named start or browser save is
available, **Game & saves** opens so you can choose where to start. Otherwise
the game boots from its configured drives. During play you can swap supplied
disks in connected drives and change your input mappings in **Controls**. The
browser stores progress in its local database.

[Playing in your browser](docs/player-browser.md) · [Controls](docs/configurations-browser.md) · [Game & saves](docs/game-library-browser.md)

### Export the Windows app and Browser demo with Docker

From the repository root, use a Buildx builder that can run Linux x64 build
containers to export both builds to `dist`.

```text
docker buildx build --platform linux/amd64 --target artifacts --output type=local,dest=./dist .
```

Docker provides the build toolchains. The first build downloads dependencies.
Both exports use ordinary release settings with LTO and PGO off. The Windows
export uses GNU tooling.

Launch `dist/windows-x64/amiga-studio.exe` on Windows.

To play Disk Patrol, use Docker Compose from the repository root to serve the
exported site in `dist/web`.

```text
docker compose -f tools/docker-browser-server/compose.yaml up web
```

Open [http://127.0.0.1:8080/](http://127.0.0.1:8080/). The server supplies the
cross-origin isolation headers needed by the Browser worker.

## Check Development Dependencies

Run this command with Python 3.11 or later from the checkout to see available
updates, installation differences and checks that could not finish.

```powershell
python tools/check_updates.py
```

The report covers development tools and packages declared in project files. It
shows versions alongside findings. Run the command with another Python
interpreter to inspect that interpreter's packages. The report leaves
dependencies and project files in place.

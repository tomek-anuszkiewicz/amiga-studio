# Amiga 500 Cycle-Exact Emulator in Rust

A cycle-exact, high-performance emulator for the **Commodore Amiga 500** (OCS).
The native app for Windows, Linux and macOS includes Game View and Developer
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

### Play the browser demo locally

Install Python 3.11 or later and Rustup. Install Trunk and the nightly
components the first time you build the browser Player.

```text
cargo install --locked trunk
rustup toolchain install nightly --component rust-src --target wasm32-unknown-unknown
python tools/app.py browser run
```

Open the address printed by the server, usually
[http://127.0.0.1:8080/](http://127.0.0.1:8080/). On a fresh browser profile,
**Disk Patrol** boots directly into Game. Its startup ROM reads the board from
the supplied DF0 disk. Click the picture to play, move with the direction keys
and press Space to fire. Press Ctrl+C in the terminal to stop the server.
The [example Library](examples/disk-patrol) contains the game, configuration
and synthetic media used by the default browser build.

[Playing in your browser](docs/player-browser.md) · [Controls](docs/configurations-browser.md) · [Game & saves](docs/game-library-browser.md)

### Play the browser demo with Docker

Install Docker with Buildx and Compose, and use a builder that can run Linux
x64 containers. On Windows, use Linux-container mode. The build downloads its
toolchain and dependencies on the first run.

```text
python tools/app.py browser build --docker --output ./dist/demo
```

Tell Compose which completed site to serve. These commands start the same
demo from the Docker build.

```powershell
$env:AMIGA_WEB_DIR = (Resolve-Path ./dist/demo).Path
docker compose -f tools/docker/compose.yaml up web
```

In a Linux or macOS shell, set `export AMIGA_WEB_DIR="$PWD/dist/demo"`
before running the Compose command. Open [http://127.0.0.1:8080/](http://127.0.0.1:8080/).
Both local and Compose servers supply the isolation headers the machine worker
needs for shared WebAssembly memory.

### Create and play a Library game in the native app

Install the native build prerequisites for your platform and run these
commands without Docker. [Developer setup](docs/developers.md#native-application)

```text
python tools/app.py native build
python tools/app.py native run
```

1. Open **Configurations**, choose a Library directory and add your Kickstart.
   Assign the ROM to a configuration and set the hardware and controls. Choose
   **Save**.
2. Open **Library** and choose **Add game**. Select the configuration and add
   a bootable ADF or a disk from an unencrypted ZIP or 7z archive. Assign it
   to **DF0** under **Startup disks** and choose **Save game**.
3. Select the game and choose **Start game**. Check that the game boots with
   the disk and controls you chose. You can also designate a saved position
   with **Add to start states** and give that position a name.

[Game Library](docs/game-library.md) · [Configurations](docs/configurations.md)

### Build your Library game for the browser

Pass the game's directory, the one containing `game.json`, as the game
argument. The builder reads the configuration and its Kickstart from the
parent Library directory. Quote the path if it contains spaces.

```text
python tools/app.py browser run "../Amiga Library/My Game" --output ./dist/my-game-local
python tools/app.py browser build "../Amiga Library/My Game" --docker --output ./dist/my-game-docker
```

The first command builds and serves the site locally. For the second, set
`AMIGA_WEB_DIR` to the absolute path of `./dist/my-game-docker` and start
Compose as in the demo instructions. To build locally and print the site path,
use `browser build` without `--docker`. When omitted, `--output` defaults to
`.agent/tmp/web-dist`.

The complete site contains `index.html`, `index.js`, `index.wasm` and
the files needed by the loader and worker. The compiled game supplies its
Kickstart, disks, controls and named start states. If any starting point or
browser save is available, **Game & saves** opens so you can choose
where to start. Otherwise the game boots from its configured drives. During
play you can swap supplied disks in connected drives and edit your input
mappings in **Controls**. The browser keeps progress in its local
database. [Game & saves](docs/game-library-browser.md)

### Export the native applications and demo together

Use the following command to export the Windows x64 player and browser demo
together. The export includes a Linux x64 player when its build and
dependency check succeed.

```text
docker buildx build --platform linux/amd64 --target artifacts --output type=local,dest=./dist .
```

Choose a fresh destination for each combined export. Buildx can leave files
from an earlier export in a directory you reuse. On Windows, keep
`dist/windows-x64/` together and open `amiga-studio.exe`. To run the Linux
player, copy `dist/linux-x64/` to a compatible desktop and open
`./amiga-studio`. Run `chmod +x amiga-studio` if copying removed the executable
permission. Start Compose with its default directory `dist/web/` to serve
the exported demo. [Linux runtime requirements](docs/developers.md#docker-linux-runtime)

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

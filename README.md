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

### Create and play a Library game in the native app

For a build without Docker, install Python 3.11 or later, Rust with Cargo, and
any other build prerequisites for your platform. [Native developer setup](docs/developers.md#native-application)

Build and open the app.

```text
python tools/app.py native run
```

If you only need the executable, use this command to build it and print its
path.

```text
python tools/app.py native build
```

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

### Play your Library game in a browser without Docker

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

<a id="export-the-native-applications-and-demo-together"></a>

### Build and export the native applications with Docker

Install Docker with Buildx and use a builder that supports Linux x64
containers. On Windows, use Linux-container mode. The first build downloads
its toolchain and dependencies. Choose a fresh export directory so that files
from an earlier export do not get mixed with the new ones.

```text
docker buildx build --platform linux/amd64 --target artifacts --output type=local,dest=./dist .
```

- On Windows, keep the contents of `dist/windows-x64/` together and open
  `amiga-studio.exe` from that directory.
- If the Linux build and dependency check succeed, the export also contains
  `dist/linux-x64/`. Copy that directory to a compatible Linux desktop and
  run `./amiga-studio` from it. If copying removed execute permission, run
  `chmod +x amiga-studio` first. [Linux runtime requirements](docs/developers.md#docker-linux-runtime)

The export also writes the Disk Patrol browser site to `dist/web/`.

<a id="play-the-browser-demo-with-docker"></a>

### Play your Library game in a browser with Docker

Use the Docker setup above. Install Python 3.11 or later for the launcher and
Docker Compose to serve the site. Pass the game directory that contains
`game.json`. If you omit it, the build packages **Disk Patrol**.

```text
python tools/app.py browser build "../Amiga Library/My Game" --docker --output ./dist/my-game-docker
```

After the build completes, set `AMIGA_WEB_DIR` to the absolute path of the
output directory so Compose serves the site you just built. In PowerShell,
run the following command.

```powershell
$env:AMIGA_WEB_DIR = (Resolve-Path ./dist/my-game-docker).Path
```

In a Linux or macOS shell, run the following command.

```sh
export AMIGA_WEB_DIR="$PWD/dist/my-game-docker"
```

In the same shell, start Compose.

```text
docker compose -f tools/docker/compose.yaml up web
```

Open [http://127.0.0.1:8080/](http://127.0.0.1:8080/) at the default port.
Compose serves `dist/web/` if you leave `AMIGA_WEB_DIR` unset. Both the local and
Compose servers send the isolation headers that let the emulator's browser
worker use shared WebAssembly memory. The site has the same contents, controls
and progress options described above. [Browser site and play instructions](#play-your-library-game-in-a-browser-without-docker)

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

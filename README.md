# Amiga 500 Cycle-Exact Emulator in Rust

A cycle-exact, high-performance emulator for the **Commodore Amiga 500** (OCS).
It is written in Rust and targets native desktops and WebAssembly.

The project focuses on playing games from floppy disk (`DF0:`, `.adf`). Hard
drives and larger expansions are outside its scope. The project grew through
human–AI pair programming and discussion of architectural choices.
[How This Emulator Was Written](docs/how_this_emulator_was_written.md)
describes how the human guided development without writing code and how
the test harness evolved.

## Find the guide for your task

- Play, change disks or save progress in [Game View](docs/player.md).
- Add a desktop game or pick a start state in the [Game Library](docs/game-library.md).
- Set up Kickstart, hardware or controls in [Configurations](docs/configurations.md).
- Inspect registers or set breakpoints in [Developer Studio](docs/debugger.md).
- Follow the [developer orientation](docs/developers.md) to build or change the
  emulator and the [verification overview](docs/testing.md) to check the result.

Open **Help** in any of the four views to read its guide while you work.
See the [documentation index](docs/README.md) for architecture and project
references.

---

## Hardware Configurations Supported

- **Basic A500** has 512 KB Chip RAM, like the early stock model without memory
  expansion.
- **Classic A500 (Recommended)** has 512 KB Chip RAM + 512 KB Slow RAM
  (1 MB total). This is the default configuration and suits the vast
  majority of Amiga games.
- **Expanded A500** has 1 MB base RAM + 4 MB Fast RAM. It represents a
  configuration for power users and professionals running productivity
  software, multitasking in Workbench or running demanding demos.
- **Target Platforms** are native desktop executables for Windows, Linux and
  macOS, and WebAssembly for play directly in the browser.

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

Open a shell in the source directory, where `Dockerfile` is located. With Docker
and its Buildx command available, run this command to put the player files in
`dist/`.

```text
docker buildx build --platform linux/amd64 --target artifacts --output type=local,dest=./dist .
```

The same command works in PowerShell and Linux or macOS shells. Docker needs
a writable destination, network access for the first build and a builder
that can run Linux x64 containers. On Windows, use Linux-container mode. On
Apple silicon, use a builder with Linux x64 emulation, such as Docker Desktop.

Buildx writes into an existing destination and can leave files from an earlier
build there. Use a fresh destination, such as `dest=./dist-2`, or move the
previous `dist` aside before running the command again. If the build fails,
treat the destination as incomplete and retry into a fresh one.

### Native Desktop Application

On Windows x64, open `dist/windows-x64/amiga-studio.exe`. Keep the complete
`windows-x64` folder together when copying it elsewhere.

If the export includes `dist/linux-x64/amiga-studio`, copy the `linux-x64`
folder to a compatible Linux x64 desktop and run `./amiga-studio` from that
folder. If the copy lost its executable permission, run
`chmod +x amiga-studio` first. Check the [Linux runtime requirements](docs/developers.md#docker-linux-runtime)
for the desktop libraries and drivers.

The desktop app opens the Game Library. Choose your library folder in
**Configurations** to find and launch games.

### Web Browser

This step requires Docker Compose. Docker Desktop includes it. On Linux with
Docker Engine, [install the Compose plugin](https://docs.docker.com/compose/install/)
if `docker compose version` is unavailable.

Serve the entire `dist/web/` directory with the included Nginx configuration.
Run this command from the source directory.

```text
docker compose -f tools/docker/compose.yaml up web
```

Open [http://127.0.0.1:8080/](http://127.0.0.1:8080/) to reach **Manual setup**.
The server sends the headers that let the background emulator use shared
WebAssembly memory in the browser. Press Ctrl+C in the serving shell to stop the server.
You can restart it with the same files.

For another export, set `AMIGA_WEB_DIR` to the absolute path of its `web`
folder before starting the server. In PowerShell, use
`$env:AMIGA_WEB_DIR = (Resolve-Path ./dist-2/web).Path`. In a Linux or macOS shell,
use `export AMIGA_WEB_DIR="$PWD/dist-2/web"`.

For direct Cargo and Trunk builds, follow the
[developer build instructions](docs/developers.md#build-and-run).

### Boot a disk directly

On desktop, open **Manual setup**. The browser opens there by default.
To add the Amiga's startup firmware, follow the
[Kickstart instructions](docs/configurations.md#kickstart).

In **Manual setup**, choose your configuration and an available Kickstart.
Choose **Select disk...** beside **DF0:** and pick a bootable ADF or an
unencrypted ZIP or 7z archive containing one. If the picker finds several
usable images, select the one you want. Choose **Start** to boot into Game
View. You can also start with empty drives.

For a display and audio test program, see the
[mixed-scene disk](tests/mixed_scene/README.md).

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

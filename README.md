# Amiga 500 Cycle-Exact Emulator in Rust

A cycle-exact, high-performance emulator for the **Commodore Amiga 500** (OCS).
It is written in Rust and targets native desktops and WebAssembly.

The project focuses on playing games from floppy disk (`DF0:`, `.adf`). Hard
drives and larger expansions are outside its scope. The project grew through
human–AI pair programming and discussion of architectural choices. The
engineering story follows how the human guided development without writing
code and how the test harness evolved.
[**How This Emulator Was Written**](docs/how_this_emulator_was_written.md)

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

The roadmap tracks the remaining implementation work. [Development roadmap](ROADMAP.md)

## Run the Emulator

Open a shell in the source directory, where `Dockerfile` is located.
With Docker and Buildx ready, run this command to build and export the player.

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
`chmod +x amiga-studio` first. [Linux runtime requirements](docs/developers.md#docker-linux-runtime)

The desktop app opens the game library. Choose your library folder in
**Configurations** to find and launch games. To boot a disk directly, open
**Manual setup**, select your own supported Kickstart ROM and ADF disk image,
and choose **Start**.
[Game library and manual setup](docs/game-library.md)

### Web Browser

This step requires Docker Compose. Docker Desktop includes it. On Linux with
Docker Engine, install the Compose plugin if `docker compose version` is
unavailable. [Install Docker Compose](https://docs.docker.com/compose/install/)

Serve the entire `dist/web/` directory with the included Nginx configuration.
Run this command from the source directory.

```text
docker compose -f tools/docker/compose.yaml up web
```

Open [http://127.0.0.1:8080/](http://127.0.0.1:8080/) to reach **Manual setup**.
The server supplies the isolation headers needed for the machine worker to use
shared WebAssembly memory. Press Ctrl+C in the serving shell to stop the server.
You can start it again with the same files.

For another export, set `AMIGA_WEB_DIR` to the absolute path of its `web`
folder before starting the server. In PowerShell, use
`$env:AMIGA_WEB_DIR = (Resolve-Path ./dist-2/web).Path`. In a Linux or macOS shell,
use `export AMIGA_WEB_DIR="$PWD/dist-2/web"`.

For direct Cargo and Trunk builds, follow the
[developer build instructions](docs/developers.md#build-and-run).

## Developer Studio & M68000 Debugger

Start a session with a supported Kickstart and a bootable disk in DF0. For a
display and audio demonstration, use the [mixed-scene disk](tests/mixed_scene/README.md).
Press **F12** in the session to open Developer Studio.

The debugger guide covers all controls and gives step-by-step instructions
for shortcuts and debugging workflows.
[**Developer Studio & Debugger Guide**](docs/debugger.md)

The developer guide provides an overview of the emulator, verification and
ways to work with the project.
[**Developer Guide & Technical Index**](docs/developers.md)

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

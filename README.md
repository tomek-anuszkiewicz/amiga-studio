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

- Play, change disks or save progress in [Game View](docs/player.md).
- Add a native Library game or pick a start state in the [Game Library](docs/game-library.md).
- Set up Kickstart, hardware or controls in [Configurations](docs/configurations.md).
- Inspect registers or set breakpoints in the native app's [Developer Studio](docs/debugger.md).
- Follow the [developer orientation](docs/developers.md) to build or change the
  emulator and the [verification overview](docs/testing.md) to check the result.

Open **Help** in Game View or **Configurations** on either platform. The native app
Game Library and Developer Studio also offer Help.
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

### Native Application

On Windows x64, open `dist/windows-x64/amiga-studio.exe`. Keep the complete
`windows-x64` folder together when copying it elsewhere.

If the export includes `dist/linux-x64/amiga-studio`, copy the `linux-x64`
folder to a compatible Linux x64 desktop and run `./amiga-studio` from that
folder. If the copy lost its executable permission, run
`chmod +x amiga-studio` first. Check the [Linux runtime requirements](docs/developers.md#docker-linux-runtime)
for the desktop libraries and drivers.

The native app opens the Game Library. In **Configurations**, choose
**Choose library directory...**, select a folder and choose **Save**.
Return to **Library** to add and launch games.

### Web Browser

This step requires Docker Compose. Docker Desktop includes it. On Linux with
Docker Engine, [install the Compose plugin](https://docs.docker.com/compose/install/)
if `docker compose version` is unavailable.

Serve the entire `dist/web/` directory with the included Nginx configuration.
Run this command from the source directory.

```text
docker compose -f tools/docker/compose.yaml up web
```

Go to [http://127.0.0.1:8080/](http://127.0.0.1:8080/) to open **Amiga 500
Player** at **Manual setup**.
The server sends the headers that let the background emulator use shared
WebAssembly memory in the browser. Press Ctrl+C in the serving shell to stop the server.
You can restart it with the same files.

For another export, set `AMIGA_WEB_DIR` to the absolute path of its `web`
folder before starting the server. In PowerShell, use
`$env:AMIGA_WEB_DIR = (Resolve-Path ./dist-2/web).Path`. In a Linux or macOS shell,
use `export AMIGA_WEB_DIR="$PWD/dist-2/web"`.

For building and running from source with Python, see the
[application commands](docs/developers.md#build-and-run).

### Boot a disk

In the native app, choose **Add game** in the Library. Add a bootable ADF or a
disk image from an unencrypted ZIP or 7z archive, assign it to **DF0** and
choose **Save game**. Select the game and choose **Start game** to boot its
managed copy. See the [Library guide](docs/game-library.md).

In the browser, choose your configuration and an available Kickstart in
**Manual setup**. Choose **Select disk...** beside **DF0:** and pick a
bootable ADF or a supported archive. Select the image you want and choose
**Start**. You can also start with empty drives. Both apps use a Kickstart
ROM supplied through [Configurations](docs/configurations.md#kickstart).

For a display and audio test program, see the
[Mixed Load FPS disk](tests/fps/mixed_load_fps/README.md).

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

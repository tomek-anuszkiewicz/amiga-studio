"""Check Chromium worker startup, video, drive activity, view changes and failures.

Build with python tools/web.py build, then run without arguments to serve
.agent/tmp/web-dist on loopback. Use --dist or --url for another build or
server. Use --browser-executable to select an explicit Chromium executable.
With an explicit executable and no distribution or URL, the test uses the
existing server at http://127.0.0.1:8080/.
Use --fatal-snapshot to also exercise a Rust trap with a prepared save state.
"""

import argparse
from base64 import b64encode
from contextlib import nullcontext
import json
from pathlib import Path
from struct import pack

from playwright.sync_api import sync_playwright

from browser_test_server import serve_distribution
from browser_test_support import DIST, browser_test_output, chromium_options, observed_context, require_distribution
from browser_player_workflow import (
    click, export_state, player_context, start_page, supply_kickstart, wait_for_gui_draw,
    wait_for_worker_output, wait_gameplay_input, wait_generation,
)


FIRST_FIELD_COLOR = 0xF00
PAL_LINE_CCKS = 227
DRIVE_SELECTION_FIELD = 20
DRIVE_SEEK_FIELD = 23


def check_startup(browser, url, delayed, output):
    with observed_context(browser.new_context(viewport={"width": 1280, "height": 800}), output) as context:
        if delayed:
            def delay_initialization(route):
                response = route.fetch()
                source = response.text()
                marker = "wasm = await init("
                assert source.count(marker) == 1, "Worker initialization boundary changed"
                source = source.replace(marker,
                    "await new Promise(resolve => setTimeout(resolve, 80));\n        " + marker)
                route.fulfill(response=response, body=source)
            context.route("**/machine_worker.js", delay_initialization)
        page = context.new_page()
        errors, console = [], []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.on("console", lambda message: console.append({"type": message.type, "text": message.text}))
        page.add_init_script("""
            const OriginalWorker = Worker;
            window.workerReport = {created:0, outputs:0, failures:[], shared:false};
            window.Worker = class extends OriginalWorker {
                constructor(url, options) {
                    super(url, options);
                    workerReport.created++;
                    this.addEventListener('message', event => {
                        if (event.data.type === 'output') workerReport.outputs++;
                        if (event.data.type === 'failed') workerReport.failures.push(event.data.message);
                    });
                }
                postMessage(message, ...transfer) {
                    if (message?.memory) workerReport.shared = message.memory.buffer instanceof SharedArrayBuffer;
                    return super.postMessage(message, ...transfer);
                }
            };
        """)
        page.goto(url)
        page.wait_for_function("workerReport.outputs > 0 || workerReport.failures.length > 0", timeout=30000)
        initial = page.evaluate("workerReport")
        assert not initial["failures"], initial
        assert initial["created"] == 1 and initial["shared"], initial
        page.wait_for_timeout(300)
        before = page.evaluate("workerReport.outputs")
        page.wait_for_timeout(300)
        after = page.evaluate("workerReport.outputs")
        assert before == after, "Paused worker repeatedly notified the GUI"
        exported_probe_hooks = page.evaluate("""async () => {
            const module = await WebAssembly.compileStreaming(fetch('gui_bg.wasm'));
            return WebAssembly.Module.exports(module).filter(item => item.name.toLowerCase().includes('runtimeprobe'));
        }""")
        assert not exported_probe_hooks, "Production artifact contains diagnostic exports"
        assert not errors, errors
        assert not any(message["type"] == "error" for message in console), console
        result = {"delayed_initialization": delayed, "initial": initial, "idle_outputs": after,
                  "page_errors": errors, "console": console}
        return result


def check_unread_video(browser, url, directory):
    """Run a colored guest while the window holds back every animation frame."""
    with observed_context(player_context(browser), directory) as context:
        errors = []
        # Keep browser event delivery active so worker outputs can be counted while
        # no GUI frame runs. Restore every queued callback exactly once on release.
        context.add_init_script("""
            const request = window.requestAnimationFrame.bind(window);
            const pending = [];
            window.holdGui = false;
            window.heldGuiFrames = 0;
            window.requestAnimationFrame = callback => request(time => {
                if (!holdGui) return callback(time);
                heldGuiFrames++;
                pending.push(callback);
            });
            window.releaseGui = () => {
                holdGui = false;
                for (const callback of pending.splice(0)) request(callback);
            };
        """)
        rom = directory / "unread-video.rom"
        image = bytearray(256 * 1024)
        image[:8] = pack(">II", 0x7F000, 0xF80100)
        # Set D0 to $2A, set COLOR00 to RGB $19E, then loop without using a disk.
        image[0x100:0x10C] = bytes.fromhex("702a 33fc 019e 00dff180 60fe")
        rom.write_bytes(image)
        page = start_page(context, url, errors)
        supply_kickstart(page, rom)
        click(page, "Start")
        wait_generation(page, 2)
        page.evaluate("holdGui = true")
        page.wait_for_function("heldGuiFrames > 0", timeout=30000, polling=20)
        start = page.evaluate("workerReport.outputs")
        page.wait_for_function("start => workerReport.outputs >= start + 5",
                               arg=start, timeout=30000, polling=20)
        outputs = page.evaluate("workerReport.outputs") - start
        page.evaluate("releaseGui()")
        page.keyboard.press("F5")
        page.wait_for_timeout(400)
        saved = export_state(page, directory / "paused.json")
        frame = saved["state"]["denise"]["frame_builder"]
        frame_number = frame["frame_number"]
        d0 = saved["state"]["cpu"]["d"][0]
        assert frame_number >= 5, f"Only {frame_number} fields completed before pause"
        assert d0 == 0x2A, f"Guest did not set D0 to $2A (observed ${d0:X})"
        assert saved["state"]["denise"]["frame_cursor"]["field_finished"]
        assert not errors and not page.evaluate("workerReport.failures"), errors
        return {"outputs_while_window_held": outputs, "paused_field": frame_number}


def write_field_color_rom(path, *, field_actions=()):
    """Write a disk-free PAL guest that marks each field with a new COLOR00."""
    rom = bytearray(256 * 1024)
    rom[:8] = pack(">II", 0x7F000, 0xF80100)
    next_field = bytes.fromhex(
        "3239 00df f004 0801 0000 67f4 "  # Wait for VPOSR line bit 8 to become set.
        "3239 00df f004 0801 0000 66f4"  # Wait for the bit to clear at the top.
    )
    actions = b"".join(
        pack(">HHBB", 0x0C42, FIRST_FIELD_COLOR + field, 0x66, len(code)) + code
        for field, code in field_actions  # CMP.W #color,D2, then BNE.S past the action.
    )
    field_loop = b"".join((
        actions,
        bytes.fromhex("33c2 00df f180"),  # MOVE.W D2,COLOR00
        next_field,
        bytes.fromhex("5242"),  # ADDQ.W #1,D2
    ))
    program = b"".join((
        pack(">HH", 0x343C, FIRST_FIELD_COLOR),  # MOVE.W #color,D2
        field_loop,
        pack(">Bb", 0x60, -len(field_loop) - 2),  # BRA.S back to the field loop.
    ))
    rom[0x100:0x100 + len(program)] = program
    path.write_bytes(rom)


def write_drive_activity_rom(path):
    write_field_color_rom(path, field_actions=(
        # Release all outputs, enable the CIA-B data direction, then select
        # empty DF0 with MOTOR off and inward direction established.
        (DRIVE_SELECTION_FIELD, bytes.fromhex(
            "13fc 00ff 00bf d100 13fc 00ff 00bf d300 13fc 00f5 00bf d100"
        )),
        # CIA-A PRA bit 4 is low at track zero on a selected drive. Stop
        # marking fields if the selection did not reach the connector.
        (DRIVE_SELECTION_FIELD + 1, bytes.fromhex("0839 0004 00bf e001 66fe")),
        # Pulse STEP once. Its release starts travel with the motor off.
        (DRIVE_SEEK_FIELD, bytes.fromhex("13fc 00f4 00bf d100 13fc 00f5 00bf d100")),
        # Two fields later TRACK0 is high and CHANGE is still low. Together
        # they show the empty drive stayed selected and left track zero.
        (DRIVE_SEEK_FIELD + 2, bytes.fromhex(
            "1239 00bf e001 0201 0014 0c01 0010 66fe"
        )),
    ))


def control_worker_mode_ticks(route):
    response = route.fetch()
    source = response.text()
    # Hold the real owner between slices, with its command queue and the DOM
    # bridge still active. Observe when it returns to waiting for more work.
    replacements = {
        "let wasm;": "let wasm;\nlet testOwnerHeld = false;",
        "    schedule++;": "    schedule++;\n    if (testOwnerHeld) return;",
        "        const delay = host_worker_tick();": """        const delay = host_worker_tick();
        if (delay === WAIT_FOR_EVENT) postMessage({type: 'test-owner-idle'});""",
        "        onmessage = event => {": """        onmessage = event => {
            if (event.data?.type === 'test-hold-owner') {
                testOwnerHeld = true;
                postMessage({type: 'test-owner-held'});
            } else if (event.data?.type === 'test-release-owner') {
                testOwnerHeld = false;
            }""",
    }
    for marker, replacement in replacements.items():
        assert source.count(marker) == 1, f"Worker scheduling boundary changed at {marker!r}"
        source = source.replace(marker, replacement)
    route.fulfill(response=response, body=source)


def hold_mode_worker(page):
    holds = page.evaluate("modeWorkerReport.holds")
    page.evaluate("modeWorker.postMessage({type: 'test-hold-owner'})")
    page.wait_for_function("holds => modeWorkerReport.holds > holds", arg=holds, timeout=30000)


def wait_for_playback(page):
    # Input arrives before a bounded execution slice, while a save command can
    # read state before the next input delivery. Wait for continuing video first.
    outputs = page.evaluate("workerReport.outputs")
    page.wait_for_function("outputs => workerReport.outputs >= outputs + 3",
                           arg=outputs, timeout=30000)


def assert_play_controls(snapshot, *, key, up, mouse=False):
    state = snapshot["state"]
    # Amiga A and B are raw keys $20 and $35. The default Port 2 joystick
    # uses the host arrow keys, with its Up contact wired to pin 1.
    held = state["keyboard"]["held"][0]
    assert bool(held & (1 << 0x20)) == key, "Unexpected Amiga A key state"
    assert not held & (1 << 0x35), "A key pressed while switching reached the Amiga"
    ports = state["game_ports"]["state"]
    assert ports["port2"]["Joystick"]["direction_contacts"] == int(up)
    assert ports["port1"]["Mouse"]["left_button"] == mouse


def check_game_studio_transitions(browser, url, directory):
    """Switch the live browser machine and exercise input and paused stepping."""
    with observed_context(player_context(browser), directory) as context:
        context.route("**/machine_worker.js", control_worker_mode_ticks)
        context.add_init_script("""
            const ModeTestWorker = Worker;
            const utcNow = Date.now();
            Date.now = () => utcNow;
            window.modeWorkerReport = {holds: 0, idle: 0};
            window.Worker = class extends ModeTestWorker {
                constructor(url, options) {
                    super(url, options);
                    window.modeWorker = this;
                    this.addEventListener('message', event => {
                        if (event.data.type === 'test-owner-held') modeWorkerReport.holds++;
                        if (event.data.type === 'test-owner-idle') modeWorkerReport.idle++;
                    });
                }
            };
        """)
        errors = []
        rom = directory / "game-studio.rom"
        write_field_color_rom(rom)
        page = start_page(context, url, errors)
        supply_kickstart(page, rom)
        click(page, "Start")
        wait_generation(page, 2)
        wait_gameplay_input(page, True)

        page.mouse.move(640, 425)
        wait_for_gui_draw(page)
        page.mouse.click(640, 425, delay=80)
        page.wait_for_function("document.pointerLockElement?.id === 'amiga_canvas'", timeout=30000)
        assert page.evaluate("observedInput.mouse"), "Game did not request pointer capture"
        page.mouse.down()
        page.keyboard.down("a")
        page.keyboard.down("ArrowUp")
        wait_for_playback(page)
        game_running = export_state(page, directory / "game-running.json", via_shortcut=True)
        assert_play_controls(game_running, key=True, up=True, mouse=True)

        hold_mode_worker(page)
        outputs = page.evaluate("workerReport.outputs")
        page.keyboard.press("F12")
        wait_gameplay_input(page, False)
        page.wait_for_function("!document.pointerLockElement", timeout=30000)
        assert not page.evaluate("observedInput.mouse"), "The pending switch kept mouse input enabled"
        page.mouse.up()
        page.keyboard.down("b")
        page.keyboard.press("F11")
        assert page.evaluate("workerReport.outputs") == outputs, "The held owner acknowledged a switch"

        idle = page.evaluate("modeWorkerReport.idle")
        page.evaluate("modeWorker.postMessage({type: 'test-release-owner'})")
        page.wait_for_function("idle => modeWorkerReport.idle > idle", arg=idle, timeout=30000)
        wait_for_gui_draw(page)
        stopped = export_state(page, directory / "studio-stopped.json", via_shortcut=True)
        assert stopped["state"]["cck"] >= game_running["state"]["cck"]
        assert stopped["state"]["denise"]["frame_cursor"]["field_finished"]
        assert_play_controls(stopped, key=False, up=False)

        page.keyboard.press("F11")
        stepped = export_state(page, directory / "studio-stepped.json", via_shortcut=True)
        assert stepped["state"]["cck"] == stopped["state"]["cck"] + 1
        assert_play_controls(stepped, key=False, up=False)
        before_line = stepped["state"]["agnus"]
        assert 0 < before_line["hpos"] < PAL_LINE_CCKS, "Fixture should be partway through a line"
        click(page, "Studio Step Line")
        line_step = export_state(page, directory / "studio-step-line.json", via_shortcut=True)
        line_cck = line_step["state"]["cck"]
        expected_line_cck = stepped["state"]["cck"] + PAL_LINE_CCKS - before_line["hpos"]
        assert line_cck == expected_line_cck, f"Step Line stopped at CCK {line_cck}, expected {expected_line_cck}"
        assert line_step["state"]["agnus"]["hpos"] == 0
        assert line_step["state"]["agnus"]["vpos"] == before_line["vpos"] + 1
        assert_play_controls(line_step, key=False, up=False)

        wait_for_worker_output(page, lambda: click(page, "Studio Game View"))
        wait_gameplay_input(page, False)
        paused_game = export_state(page, directory / "game-paused.json")
        assert paused_game["state"] == line_step["state"], "Leaving paused Studio changed the machine"

        # A paused Game repaint has no inspection to refresh. The owner
        # has already supplied this game image and the test keeps UTC fixed.
        wait_for_gui_draw(page)
        idle_output = page.evaluate("workerReport.outputs")
        page.set_viewport_size({"width": 1360, "height": 840})
        wait_for_gui_draw(page)
        page.set_viewport_size({"width": 1280, "height": 800})
        wait_for_gui_draw(page)
        assert page.evaluate("workerReport.outputs") == idle_output, "Game resize requested owner work"

        # Queue both F12 requests before the owner can acknowledge either.
        # The older Studio request must leave the paused Game intact.
        hold_mode_worker(page)
        page.keyboard.press("F12")
        wait_for_gui_draw(page)
        page.keyboard.press("F12")
        wait_for_gui_draw(page)
        wait_for_worker_output(page, lambda: page.evaluate("modeWorker.postMessage({type: 'test-release-owner'})"))
        page.keyboard.press("F11")
        still_paused = export_state(page, directory / "game-after-studio-shortcut.json")
        assert still_paused["state"] == paused_game["state"], "The earlier Studio request or shortcut changed Game"
        wait_for_worker_output(page, lambda: page.keyboard.press("F12"))
        page.keyboard.press("F5")
        wait_gameplay_input(page, True)
        page.keyboard.down("a")
        page.keyboard.down("ArrowUp")
        page.keyboard.down("b")
        wait_for_playback(page)
        repeats = export_state(page, directory / "studio-held-repeats.json", via_shortcut=True)
        assert_play_controls(repeats, key=False, up=False)
        for host_key in ("a", "ArrowUp", "b"):
            page.keyboard.up(host_key)
        page.keyboard.down("a")
        page.keyboard.down("ArrowUp")
        wait_for_playback(page)
        fresh_studio = export_state(page, directory / "studio-fresh-input.json", via_shortcut=True)
        assert fresh_studio["state"]["cck"] > line_cck
        assert_play_controls(fresh_studio, key=True, up=True)

        hold_mode_worker(page)
        outputs = page.evaluate("workerReport.outputs")
        page.keyboard.press("F12")
        wait_gameplay_input(page, False)
        assert page.evaluate("workerReport.outputs") == outputs, "The held owner acknowledged a switch"
        idle = page.evaluate("modeWorkerReport.idle")
        page.evaluate("modeWorker.postMessage({type: 'test-release-owner'})")
        page.wait_for_function("idle => modeWorkerReport.idle > idle", arg=idle, timeout=30000)
        wait_for_gui_draw(page)

        returned = export_state(page, directory / "game-returned-paused.json")
        assert returned["state"]["cck"] >= fresh_studio["state"]["cck"]
        assert returned["state"]["denise"]["frame_cursor"]["field_finished"]
        still_paused = export_state(page, directory / "game-still-paused.json")
        assert still_paused["state"] == returned["state"], "Game advanced before an explicit Resume"
        assert_play_controls(returned, key=False, up=False)

        page.keyboard.press("F5")
        wait_gameplay_input(page, True)
        wait_for_playback(page)
        resumed = export_state(page, directory / "game-resumed.json")
        assert resumed["state"]["cck"] > returned["state"]["cck"], "Resume did not advance Game"
        assert_play_controls(resumed, key=False, up=False)
        assert page.evaluate("observedGeneration") == 2, "View changes replaced the runtime generation"
        worker_failures = page.evaluate("workerReport.failures")
        assert not errors and not worker_failures, (errors, worker_failures)
        return {"running_game_cck": game_running["state"]["cck"],
                "stopped_studio_cck": stopped["state"]["cck"],
                "stepped_cck": stepped["state"]["cck"],
                "line_step_cck": line_cck,
                "returned_game_cck": returned["state"]["cck"],
                "resumed_game_cck": resumed["state"]["cck"], "generation": 2}


# Keep RTC queries from adding worker replies to the counted video notifications.
# Playback still uses the live monotonic clock in each realm.
HELD_VIDEO_CLOCK = "Date.now = () => 1795958400123;\n"


def control_worker_video_ticks(route):
    response = route.fetch()
    source = response.text()
    # Stop between real worker ticks, after the notification and matching shared
    # image/status have been published. Both the producer and the GUI use Wasm.
    replacements = {
        "let wasm;": """let wasm;
let testOutputCount = 0;
let testOutputLimit = 12;
const testPostMessage = globalThis.postMessage.bind(globalThis);
globalThis.postMessage = (message, ...options) => {
    if (message.type === 'output') testOutputCount++;
    testPostMessage(message, ...options);
};""",
        "    schedule++;": """    schedule++;
    if (testOutputCount >= testOutputLimit) return;""",
        "        const delay = host_worker_tick();": """        const delay = host_worker_tick();
        if (testOutputCount >= testOutputLimit) {
            testPostMessage({type: 'test-video-held', outputs: testOutputCount});
            return;
        }""",
        "        onmessage = event => {": """        onmessage = event => {
            if (event.data?.type === 'test-video-advance') {
                testOutputLimit = testOutputCount + event.data.outputs;
            }""",
    }
    for marker, replacement in replacements.items():
        assert source.count(marker) == 1, f"Worker scheduling boundary changed at {marker!r}"
        source = source.replace(marker, replacement)
    route.fulfill(response=response, body=HELD_VIDEO_CLOCK + source)


def displayed_colors(page, clip):
    png = page.screenshot(clip=clip)
    return page.evaluate("""async encoded => {
        const png = Uint8Array.from(atob(encoded), byte => byte.charCodeAt(0));
        const image = await createImageBitmap(new Blob([png], {type: 'image/png'}));
        const canvas = new OffscreenCanvas(image.width, image.height);
        const context = canvas.getContext('2d');
        context.drawImage(image, 0, 0);
        image.close();
        const rgba = context.getImageData(0, 0, canvas.width, canvas.height).data;
        const colors = new Set();
        for (let i = 0; i < rgba.length; i += 4) {
            colors.add(`${rgba[i]},${rgba[i + 1]},${rgba[i + 2]}`);
        }
        return [...colors].sort();
    }""", b64encode(png).decode("ascii"))


def displayed_center_colors(page):
    # Read a patch well inside the displayed guest image in the player viewport.
    return displayed_colors(page, {"x": 632, "y": 412, "width": 16, "height": 16})


def marker_rgb(field):
    color = FIRST_FIELD_COLOR + field
    return ",".join(str(17 * ((color >> shift) & 15)) for shift in (8, 4, 0))


def advance_held_worker(page, outputs):
    initial = page.evaluate("window.videoWorkerHeldAt")
    page.evaluate("outputs => videoWorker.postMessage({type: 'test-video-advance', outputs})", outputs)
    page.wait_for_function("expected => window.videoWorkerHeldAt === expected && hasHeldGuiFrame()",
                           arg=initial + outputs, timeout=30000, polling=20)
    return page.evaluate("window.videoWorkerHeldAt") - initial


def draw_held_gui_frame(page):
    page.wait_for_function("hasHeldGuiFrame()", timeout=30000, polling=20)
    page.evaluate("drawOneHeldGuiFrame()")
    page.evaluate("waitForCompositor()")


def check_drive_activity_after_skipped_fields(page, initial_field):
    # Sample the DF0 light between its label and dropdown at the player viewport.
    clip = {"x": 1096, "y": 70, "width": 32, "height": 18}
    idle_color, active_color = "46,54,70", "52,211,153"
    selected_field = DRIVE_SELECTION_FIELD + 1
    quiet_field = DRIVE_SEEK_FIELD + 2
    assert initial_field < DRIVE_SELECTION_FIELD

    # Hold the GUI clock while taking screenshots. Worker time remains live.
    page.evaluate("freezeGuiClock()")
    advance_held_worker(page, selected_field - initial_field)
    draw_held_gui_frame(page)
    assert displayed_center_colors(page) == [marker_rgb(selected_field)], (
        "Guest did not confirm DF0 selection"
    )
    selected = displayed_colors(page, clip)
    assert idle_color in selected and active_color not in selected, (
        f"Expected idle after selecting empty DF0, saw {selected}"
    )

    # Skip the field that began the seek and the following field. The first
    # resumed GUI frame must see the latest picture and the retained activity.
    advance_held_worker(page, quiet_field - selected_field)
    assert displayed_colors(page, clip) == selected, "DF0 changed while GUI frames were held"
    draw_held_gui_frame(page)
    assert displayed_center_colors(page) == [marker_rgb(quiet_field)], (
        "Guest did not confirm DF0 left track zero while selected and empty"
    )
    active = displayed_colors(page, clip)
    assert active_color in active, f"DF0 did not light after the skipped seek field: {active}"

    # No new worker output is needed for the light to return to idle.
    outputs = page.evaluate("workerReport.outputs")
    page.evaluate("advanceGuiClock(200)")
    draw_held_gui_frame(page)
    expired = displayed_colors(page, clip)
    assert expired == selected, f"DF0 did not return to its idle appearance: {expired}"
    assert page.evaluate("workerReport.outputs") == outputs, "DF0 idle required new worker output"
    return {"first_field_after_selection": selected_field, "seek_field": DRIVE_SEEK_FIELD,
            "first_resumed_field": quiet_field, "active_rgb": active_color, "idle_rgb": idle_color}


def check_latest_video_after_window_resumes(browser, url, directory):
    """Present the newest picture and retained drive activity after a GUI hold."""
    with observed_context(player_context(browser), directory) as context:
        errors = []
        context.route("**/machine_worker.js", control_worker_video_ticks)
        context.add_init_script(HELD_VIDEO_CLOCK)
        context.add_init_script("""
            const VideoWorker = Worker;
            window.Worker = class extends VideoWorker {
                constructor(url, options) {
                    super(url, options);
                    window.videoWorker = this;
                    this.addEventListener('message', event => {
                        if (event.data.type === 'test-video-held') window.videoWorkerHeldAt = event.data.outputs;
                    });
                }
            };
            const request = window.requestAnimationFrame.bind(window);
            const pending = [];
            let held = false;
            const realNow = performance.now.bind(performance);
            let guiTime;
            performance.now = () => guiTime ?? realNow();
            window.freezeGuiClock = () => { guiTime = realNow(); };
            window.advanceGuiClock = elapsed => { guiTime += elapsed; };
            window.requestAnimationFrame = callback => request(time => {
                if (held) pending.push(callback);
                else callback(time);
            });
            window.holdGuiFrames = () => { held = true; };
            window.hasHeldGuiFrame = () => pending.length > 0;
            window.waitForCompositor = () => new Promise(resolve => request(() => request(resolve)));
            window.drawOneHeldGuiFrame = () => new Promise(resolve => {
                const callback = pending.shift();
                if (!callback) throw new Error('No held GUI frame');
                request(time => {
                    callback(time);
                    resolve();
                });
            });
        """)
        rom = directory / "field-colors.rom"
        write_drive_activity_rom(rom)
        page = start_page(context, url, errors)
        supply_kickstart(page, rom)
        click(page, "Start")
        wait_generation(page, 2)
        # Startup replies also notify the window. Identify the first visible
        # marker from the screenshot once the worker has stopped ticking.
        page.wait_for_function("window.videoWorkerHeldAt === 12", timeout=30000)
        initial_outputs = page.evaluate("window.videoWorkerHeldAt")
        page.evaluate("waitForCompositor()")
        page.evaluate("holdGuiFrames()")
        initial = displayed_center_colors(page)
        first_marker = next((field for field in range(initial_outputs + 1)
                             if initial == [marker_rgb(field)]), None)
        assert first_marker is not None, f"Expected a guest field marker, saw {initial}"

        # At normal speed with no new commands, each output from the running
        # worker announces one complete progressive picture. Each picture
        # has its own marker, including the pictures the GUI should skip.
        more_outputs = 5
        outputs_while_held = advance_held_worker(page, more_outputs)
        held = displayed_center_colors(page)
        assert held == initial, f"Picture changed while GUI frames were held: {held}"
        draw_held_gui_frame(page)
        resumed = displayed_center_colors(page)
        expected_marker = first_marker + more_outputs
        expected = marker_rgb(expected_marker)
        assert resumed == [expected], f"First resumed draw should show {expected}, saw {resumed}"
        drive_activity = check_drive_activity_after_skipped_fields(page, expected_marker)
        worker_failures = page.evaluate("workerReport.failures")
        assert not errors and not worker_failures, (errors, worker_failures)
        return {"initial_marker": first_marker, "initial_rgb": initial, "held_rgb": held,
                "expected_marker": expected_marker, "first_resumed_rgb": resumed,
                "outputs_while_window_held": outputs_while_held, "drive_activity": drive_activity}


def check_failure_delivery(browser, url, output, screenshot):
    """Inject at the JS boundary; real Rust invariant trap coverage is separate."""
    diagnostic = "Injected worker invariant: original diagnostic"
    with observed_context(browser.new_context(viewport={"width": 1280, "height": 800}), output) as context:

        def fail_first_tick(route):
            response = route.fetch()
            source = response.text()
            marker = "const delay = host_worker_tick();"
            assert source.count(marker) == 1, "Worker execution boundary changed"
            # Model the hook's retained pre-trap message and a subsequent generic
            # Wasm trap. The original diagnostic must win at the existing catch.
            source = source.replace(marker,
                f"globalThis.machineFailureMessage = {json.dumps(diagnostic)};\n"
                "        throw new Error('Generic Wasm trap must not replace the diagnostic');")
            source = source.replace("wasm.__wbindgen_thread_destroy();",
                "postMessage({type: 'unexpected_cleanup'});\n            wasm.__wbindgen_thread_destroy();")
            route.fulfill(response=response, body=source)

        context.route("**/machine_worker.js", fail_first_tick)
        page = context.new_page()
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.add_init_script("""
            const OriginalWorker = Worker;
            window.failureReport = {messages:[], terminations:0};
            window.Worker = class extends OriginalWorker {
                constructor(url, options) {
                    super(url, options);
                    this.addEventListener('message', event => failureReport.messages.push(event.data));
                }
                terminate() {
                    failureReport.terminations++;
                    return super.terminate();
                }
            };
        """)
        page.goto(url)
        page.wait_for_function("failureReport.terminations === 1", timeout=30000)
        page.wait_for_timeout(300)
        report = page.evaluate("failureReport")
        assert report["messages"] == [{"type": "failed", "message": diagnostic}], report
        assert not errors, errors
        if screenshot:
            page.screenshot(path=str(screenshot))
        return {"injection_boundary": "JavaScript pre-trap diagnostic storage", "report": report,
                "page_errors": errors}



def check_rust_failure(browser, url, snapshot, output, screenshot):
    """Load an ordinary state file and execute its forced DMA queue overflow."""
    with observed_context(browser.new_context(viewport={"width": 1280, "height": 800}), output) as context:
        def observe_generation(route):
            response = route.fetch()
            source = response.text()
            marker = "export function set_host_input_enabled(mouse, gamepads, interval_ms, generation) {"
            assert source.count(marker) == 1
            source = source.replace(marker, marker + "\n    globalThis.observedGeneration = Number(generation);")
            route.fulfill(response=response, body=source)
        def observe_cleanup(route):
            response = route.fetch()
            source = response.text().replace("wasm.__wbindgen_thread_destroy();",
                "postMessage({type:'unexpected_cleanup'}); wasm.__wbindgen_thread_destroy();")
            route.fulfill(response=response, body=source)
        context.route("**/host_bridge.js", observe_generation)
        context.route("**/machine_worker.js", observe_cleanup)
        page = context.new_page()
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        state = snapshot.read_bytes()
        context.route("**/forced-invariant.json", lambda route: route.fulfill(body=state, content_type="application/json"))
        page.add_init_script("""
            const OriginalWorker = Worker;
            window.rustFailure = {messages:[], terminations:0};
            window.Worker = class extends OriginalWorker {
                constructor(url, options) {
                    super(url, options);
                    this.addEventListener('message', event => rustFailure.messages.push(event.data));
                }
                terminate() { rustFailure.terminations++; return super.terminate(); }
            };
        """)
        page.add_init_script("window.showOpenFilePicker = async () => [{getFile: async () => new File([await (await fetch('/forced-invariant.json')).blob()], 'forced-invariant.json', {type:'application/json'})}];")
        page.goto(url)
        page.wait_for_function("globalThis.observedGeneration === 1", timeout=30000)
        page.wait_for_timeout(400)
        # Use the application shortcut for explicit state-file import.
        page.keyboard.press("Control+l")
        page.wait_for_timeout(1500)
        if screenshot:
            page.screenshot(path=str(screenshot))
        page.wait_for_function("globalThis.observedGeneration === 2", timeout=30000)
        page.keyboard.press("F5")
        page.wait_for_function("rustFailure.terminations === 1", timeout=30000)
        page.wait_for_timeout(300)
        report = page.evaluate("rustFailure")
        failures = [item for item in report["messages"] if item["type"] == "failed"]
        assert len(failures) == 1, report
        message = failures[0]["message"]
        for expected in ("Mutation queue overflow", "queue=Paula", "CCK=Some(1)",
                         "producer=DMA", "capacity=32", "occupancy=32"):
            assert expected in message, message
        assert not any(item["type"] in ("stopped", "unexpected_cleanup") for item in report["messages"]), report
        count = len(report["messages"])
        # A failed owner must not restart or publish more work after another Run.
        page.keyboard.press("F5")
        page.wait_for_timeout(300)
        assert page.evaluate("rustFailure.messages.length") == count
        assert page.evaluate("rustFailure.terminations") == 1
        assert not errors, errors
        if screenshot:
            page.screenshot(path=str(screenshot))
        return {"boundary": "real Rust panic hook and Wasm trap after loading a forced DMA state",
                "report": report, "page_errors": errors}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--browser-executable")
    origin = parser.add_mutually_exclusive_group()
    origin.add_argument("--url")
    origin.add_argument("--dist", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--fatal-snapshot", type=Path)
    args = parser.parse_args()
    if not __debug__:
        parser.error("The browser worker runtime test requires Python assertions")
    url = args.url
    if args.browser_executable and args.dist is None and url is None:
        url = "http://127.0.0.1:8080/"
    if url is not None:
        application = nullcontext(url)
    else:
        dist = args.dist or DIST
        require_distribution(dist)
        application = serve_distribution(dist)
    with browser_test_output("browser-worker-runtime") as output:
        with application as url, sync_playwright() as playwright:
            browser = playwright.chromium.launch(**chromium_options(playwright.chromium, args.browser_executable))
            try:
                results = run_cases(browser, url, output, args.output, args.fatal_snapshot)
            finally:
                browser.close()
    encoded = json.dumps(results, indent=2)
    if args.output:
        args.output.write_text(encoded, encoding="utf-8")
    print(encoded)


def run_cases(browser, url, output, report, fatal_snapshot):
    results = {
        "browser": browser.version,
        "cases": [
            check_startup(browser, url, False, output / "startup"),
            check_startup(browser, url, True, output / "delayed-startup"),
        ],
        "game_studio_transitions": check_game_studio_transitions(browser, url, output / "game-studio"),
        "unread_video": check_unread_video(browser, url, output / "unread-video"),
        "latest_video_after_window_resumes": check_latest_video_after_window_resumes(
            browser, url, output / "latest-video",
        ),
        "failure": check_failure_delivery(
            browser, url, output / "injected-failure", report.with_suffix(".png") if report else None,
        ),
    }
    if fatal_snapshot:
        results["rust_failure"] = check_rust_failure(
            browser, url, fatal_snapshot, output / "rust-failure",
            report.with_name(report.stem + "-rust.png") if report else None,
        )
    return results


if __name__ == "__main__":
    main()

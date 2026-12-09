"""Check Chromium Player controls, worker startup, video, drives and failures.

Run through Verify to build the standard browser distributions and compile
the worker suite's synthetic Library fixture. Use --dist or --url for the
release startup and progress checks with another packaged Player.
Use --observation-dist for an existing observation build of the worker guest,
and --browser-executable to select an explicit Chromium executable.
With an explicit executable and no --dist or --url, serve the release case
at http://127.0.0.1:8080/ before running this script.
Use --rust-failure to also exercise a real Rust trap in the observation build.
"""

import argparse
from base64 import b64encode
from contextlib import nullcontext
from io import BytesIO
import json
from pathlib import Path
import re
from shutil import copyfile
from struct import pack
import sys
from time import monotonic
from urllib.parse import urlparse

from PIL import Image
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tests/e2e"))
sys.path.insert(0, str(ROOT / "crates/gui/tests"))

from browser_test_server import serve_distribution
from browser_support import (
    DIST, VIEWPORT_DEVICE_SCALE_FACTOR, browser_test_output, build_browser_distribution,
    chromium_options, observed_context, require_distribution, write_library_fixture,
)
from browser_player_workflow import (
    APPLICATION_TITLE, CONTROL_POINTS, VIEWPORT, browser_record, check_offline_help, check_player_controls, check_restored_state,
    click, capture_state, observe_owner, observe_player_context, player_context, start_page,
    wait_for_gui_draw, wait_gameplay_input, wait_generation,
)
from overlap import check_overlap_after_queue_space_returns, check_overlap_during_initialization


FIRST_FIELD_COLOR = 0xF00
DRIVE_SELECTION_FIELD = 20
DRIVE_SEEK_FIELD = 23
# Canvas controls in the worker fixture at the one-to-one viewport scale.
WORKER_GAME_HELP = (295, 17)
DEMO_GAME_HELP = (284, 17)
GAME_OPEN_CONTROLS = (874, 47)
WIDE_HELP_VIEWPORT = {"width": 1280, "height": 480}
INPUT_POINTS = {
    "mouse sensitivity": (137, 68),
    "joystick source": (127, 150),
    "keyboard source": (90, 177),
    "controller shortcuts": (65, 349),
    "add controller shortcut": (331, 421),
    "keyboard remapping": (64, 372),
    "add key override": (260, 415),
    "arrow keys mapping": (50, 431),
    "keyboard up binding": (85, 522),
    "controller up binding": (160, 522),
}


def check_startup(browser, url, delayed, output):
    with observed_context(player_context(browser), output) as context:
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
        page.add_init_script("""(() => {
            const StartupWorker = Worker;
            window.startupWorker = {created:0, shared:false};
            window.Worker = class extends StartupWorker {
                constructor(url, options) {
                    super(url, options);
                    startupWorker.created++;
                }
                postMessage(message, ...transfer) {
                    if (message?.memory) startupWorker.shared = message.memory.buffer instanceof SharedArrayBuffer;
                    return super.postMessage(message, ...transfer);
                }
            };
        })();""")
        with page.expect_response(lambda response: urlparse(response.url).path.endswith("/index.wasm")) as wasm:
            document = page.goto(url)
        assert f"<title>{APPLICATION_TITLE}</title>" in document.text()
        assert page.title() == APPLICATION_TITLE
        assert page.evaluate("crossOriginIsolated"), "The Player page was not isolated"
        check_player_controls(wasm.value.body())
        wait_gameplay_input(page, True)
        wait_for_playback(page)
        initial = page.evaluate("workerReport")
        assert not initial["failures"], initial
        startup = page.evaluate("startupWorker")
        assert startup == {"created": 1, "shared": True}, startup
        bridge_modules = page.evaluate("""() => [...new Set(performance.getEntriesByType('resource')
            .map(entry => new URL(entry.name))
            .filter(url => url.pathname.endsWith('/host_bridge.js'))
            .map(url => url.pathname + url.search + url.hash))]""")
        assert len(bridge_modules) == 1, f"Expected one production host bridge module, saw {bridge_modules}"

        # A fresh package runs as soon as its game starts. Stop that machine
        # before measuring whether its worker and the window both settle.
        page.locator("#amiga_canvas").focus()
        page.keyboard.press("F5")
        wait_gameplay_input(page, False)
        page.wait_for_timeout(300)
        before = page.evaluate("workerReport")
        page.wait_for_timeout(300)
        after = page.evaluate("workerReport")
        assert before == after, f"Paused machine exchanged worker messages: {before}, {after}"
        page.keyboard.press("F5")
        wait_gameplay_input(page, True)
        wait_for_playback(page)
        resumed = page.evaluate("workerReport")
        assert resumed["wakes"] > after["wakes"] and resumed["outputs"] > after["outputs"], resumed
        assert not resumed["failures"], resumed

        exported_probe_hooks = page.evaluate("""async () => {
            const module = await WebAssembly.compileStreaming(fetch('index.wasm'));
            return WebAssembly.Module.exports(module).filter(
                item => /runtimeprobe|worker_observe|worker_test_panic|arm_emulation_failure|overlap_test_queue/i.test(item.name));
        }""")
        assert not exported_probe_hooks, "Production artifact contains diagnostic exports"
        assert not errors, errors
        assert not any(message["type"] == "error" for message in console), console
        result = {"delayed_initialization": delayed, "startup": startup, "bridge_modules": bridge_modules,
                  "initial": initial,
                  "idle": after, "resumed": resumed, "page_errors": errors, "console": console}
        return result


def check_unread_video(browser, url, directory):
    """Run a colored guest while the window holds back every animation frame."""
    with observed_context(player_context(browser), directory) as context:
        errors = []
        # Keep browser event delivery active while drawing is held. Restore
        # every queued callback exactly once on release.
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
        page = start_page(context, url, errors)
        wait_gameplay_input(page, True)
        page.evaluate("holdGui = true")
        page.wait_for_function("heldGuiFrames > 0", timeout=30000, polling=20)
        started = observe_owner(page)
        started_field = started["snapshot"]["state"]["denise"]["frame_builder"]["frame_number"]
        deadline = monotonic() + 30
        while True:
            held = observe_owner(page)
            held_field = held["snapshot"]["state"]["denise"]["frame_builder"]["frame_number"]
            if held_field >= started_field + 5:
                break
            assert monotonic() < deadline, "Fewer than five guest fields finished while GUI frames were held"
            page.wait_for_timeout(20)
        assert held["cck"] > started["cck"], (started["cck"], held["cck"])
        page.evaluate("releaseGui()")
        page.keyboard.press("F5")
        wait_gameplay_input(page, False)
        owner_is_paused(page, page.evaluate("observedGeneration"), speed=1.0)
        saved = capture_state(page, directory / "paused.json")
        frame = saved["state"]["denise"]["frame_builder"]
        frame_number = frame["frame_number"]
        d0 = saved["state"]["cpu"]["d"][0]
        assert frame_number >= held_field, f"Field number went backward from {held_field} to {frame_number}"
        assert d0 == 0x2A, f"Guest did not set D0 to $2A (observed ${d0:X})"
        assert saved["state"]["denise"]["frame_cursor"]["field_finished"]
        assert not errors and not page.evaluate("workerReport.failures"), errors
        return {"starting_field": started_field, "field_while_window_held": held_field,
                "starting_cck": started["cck"], "cck_while_window_held": held["cck"],
                "paused_field": frame_number, "d0": d0}


def field_color_rom(*, field_actions=()):
    """Prepare a disk-free PAL guest that marks D0 and each complete field."""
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
        bytes.fromhex("702a"),  # MOVEQ #$2A,D0
        pack(">HH", 0x343C, FIRST_FIELD_COLOR),  # MOVE.W #color,D2
        field_loop,
        pack(">Bb", 0x60, -len(field_loop) - 2),  # BRA.S back to the field loop.
    ))
    rom[0x100:0x100 + len(program)] = program
    return bytes(rom)


def drive_activity_rom():
    return field_color_rom(field_actions=(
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


def wait_for_playback(page):
    # A save can be processed before input reaches the next execution slice.
    # Wait for guest fields before checking the captured input state.
    outputs = page.evaluate("workerReport.outputs")
    page.wait_for_function("outputs => workerReport.outputs >= outputs + 3",
                           arg=outputs, timeout=30000)


def assert_play_controls(snapshot, *, key=False, up=False, mouse=False):
    state = snapshot["state"]
    # Amiga A and B have raw keycodes $20 and $35. Joystick Up is pin 1.
    held = state["keyboard"]["held"][0]
    assert bool(held & (1 << 0x20)) == key, "Unexpected Amiga A key state"
    assert not held & (1 << 0x35), "Input sent while unfocused reached the Amiga"
    ports = state["game_ports"]["state"]
    assert ports["port2"]["Joystick"]["direction_contacts"] == int(up)
    assert ports["port1"]["Mouse"]["left_button"] == mouse


def capture_play_controls(page, path, *, up=False, mouse=False):
    # Browser keys pass through a GUI frame before the worker takes them from
    # its input queue. A direct owner read can arrive while that work is pending.
    for _ in range(10):
        wait_for_gui_draw(page)
        snapshot = capture_state(page, path)
        state = snapshot["state"]
        held = state["keyboard"]["held"][0]
        assert not held & (1 << 0x35), "Input sent while unfocused reached the Amiga"
        ports = state["game_ports"]["state"]
        if (held & (1 << 0x20)
                and ports["port2"]["Joystick"]["direction_contacts"] == int(up)
                and ports["port1"]["Mouse"]["left_button"] == mouse):
            break
        page.wait_for_timeout(100)
    assert_play_controls(snapshot, key=True, up=up, mouse=mouse)
    return snapshot

PAD_ID = "00000000-0000-4000-8000-000000000001"
PAD_NAME = "Player fixture controller"
PAD_IDENTITY = f"{PAD_ID}:0:{PAD_NAME}"
DEBUG_BUTTON = 8
UP_BUTTON = 12
EDITED_UP_BUTTON = 3
MOUSE_RELEASE_BUTTON = 9
AMIGA_ESCAPE = 0x45
CONTROL_GAME = "worker-controls"
VIDEO_GAME = "worker-video"
DARK_GAME_APPEARANCE = "(theme:Dark,theme_selected:true,screen_scale:Fit,zoom_factor:1.0)"
SAVED_GAME_APPEARANCE = "(theme:Light,theme_selected:true,screen_scale:Half,zoom_factor:1.25)"
NESTED_PREFERENCES = (
    "(game_appearance:{appearance},"
    "studio_appearance:(theme:ClassicWorkbench,theme_selected:true,screen_scale:Fit,zoom_factor:1.0),"
    "view_mode:Developer,show_microcode:true,temporal_capacity:128,disasm_pane_width:500.0,"
    "crt_pane_height:300.0,right_dock_bottom_height:240.0)"
)
FLAT_PREFERENCES = (
    "(theme:ClassicWorkbench,view_mode:Developer,screen_scale:One,show_microcode:true,"
    "temporal_capacity:128,disasm_pane_width:500.0,crt_pane_height:300.0,right_dock_bottom_height:240.0)"
)
PANEL_SAMPLE = {"x": 1225, "y": 440, "width": 8, "height": 8}
STORED_CONFIGURATIONS = (
    '(configurations:[(id:"standard",name:"Previously saved A500",preset:Standard1Mb,video:Pal,rom:"",'
    'drives:(true,false,false,false),ports:((device:Mouse,source:SystemMouse),'
    f'(device:Joystick,source:Gamepad(identity:"{PAD_IDENTITY}",mapping:"arrows"))),'
    'mouse_sensitivity:1.25,keyboard:[],frontend:(release:"",pause:"F8",save:"F6",load:"F9"),'
    f'gamepad_shortcuts:[(identity:"{PAD_IDENTITY}",button:{DEBUG_BUTTON},action:Debug)])],'
    'mappings:[(id:"arrows",name:"Arrow keys",keys:(76,77,79,78,49,50),buttons:(12,13,14,15,0,1),'
    'axes:(0,1),threshold:0.5),(id:"wasd",name:"WASD",keys:(17,33,32,34,38,39),buttons:(12,13,14,15,0,1),'
    'axes:(0,1),threshold:0.5)],selected:"standard",next_mapping_id:1)'
)


def build_worker_games(directory, *, observation):
    video_game = write_library_fixture(directory / "video-library", VIDEO_GAME,
                                       "Worker field colors", drive_activity_rom())
    video_dist = directory / "site" / "video"
    build_browser_distribution(video_dist, game=video_game)
    build_browser_distribution(directory / "site" / "video-observation", game=video_game, observation=True)
    if observation is None:
        control_game = write_library_fixture(
            directory / "control-library", CONTROL_GAME, "Worker input", field_color_rom(),
            configuration={
                "ports": [
                    {"device": "Mouse", "source": "SystemMouse"},
                    {"device": "Joystick", "source": {"Gamepad": {"identity": PAD_IDENTITY, "mapping": "arrows"}}},
                ],
                "gamepad_shortcuts": [{"identity": PAD_IDENTITY, "button": DEBUG_BUTTON, "action": "Debug"}],
            },
        )
        build_browser_distribution(directory / "site" / "controls", game=control_game, observation=True)


def install_legacy_player_inputs(context, url):
    # Seed stale configuration and appearance settings. The packaged profile
    # uses F5 to pause, while this retired catalog would map the action to F8.
    seed = json.dumps({
        "url": url, "preferences": NESTED_PREFERENCES.format(appearance=DARK_GAME_APPEARANCE),
        "configurations": STORED_CONFIGURATIONS,
        "padId": PAD_ID, "padName": PAD_NAME,
    })
    context.add_init_script(f"""(() => {{
        const fixture = {seed};
        if (location.origin !== new URL(fixture.url).origin) return;
        if (!sessionStorage.getItem('playerFixtureSeeded')) {{
            localStorage.setItem('app', fixture.preferences);
            localStorage.setItem('player_configurations', fixture.configurations);
            sessionStorage.setItem('playerFixtureSeeded', 'true');
        }}
        // Host RTC updates can request worker work independently of a resize.
        const utc = Date.now();
        Date.now = () => utc;
        const uuid = crypto.randomUUID.bind(crypto);
        let sampling = false;
        crypto.randomUUID = () => sampling ? fixture.padId : uuid();
        const pad = {{
            index: 0, id: fixture.padName, connected: true, axes: [0, 0],
            buttons: Array.from({{length: 16}}, () => ({{pressed: false}})),
        }};
        window.playerPad = {{samples: 0, pad}};
        Object.defineProperty(navigator, 'getGamepads', {{value: () => {{
            playerPad.samples++;
            sampling = true;
            queueMicrotask(() => {{ sampling = false; }});
            return [pad];
        }}}});
    }})();""")


def set_pad_buttons(page, *pressed):
    samples = page.evaluate("""pressed => {
        playerPad.pad.buttons.forEach((button, index) => { button.pressed = pressed.includes(index); });
        return playerPad.samples;
    }""", list(pressed))
    page.wait_for_function("count => playerPad.samples > count", arg=samples, timeout=30000)
    wait_for_gui_draw(page)


def capture_game(page):
    page.mouse.move(640, 425)
    wait_for_gui_draw(page)
    page.mouse.click(640, 425, delay=80)
    page.wait_for_function("document.pointerLockElement?.id === 'amiga_canvas'", timeout=30000)
    assert page.evaluate("observedInput.mouse && document.hasFocus()")
    wait_for_gui_draw(page)


def check_focus_loss(context, page, directory):
    # Lose focus by changing tabs, then deliver an ordinary key to the old page.
    # Keep the controller held across the blur so reactivation has to see neutral.
    other_page = context.new_page()
    # Playwright ordinarily gives each tab emulated focus, including background tabs.
    foreground = context.new_cdp_session(page)
    background = context.new_cdp_session(other_page)
    try:
        foreground.send("Emulation.setFocusEmulationEnabled", {"enabled": False})
        background.send("Emulation.setFocusEmulationEnabled", {"enabled": False})
        other_page.bring_to_front()
        page.wait_for_function("!document.hasFocus() && !document.pointerLockElement", timeout=30000,
                               polling=100)
        deadline = monotonic() + 30
        while True:
            background_state = observe_owner(page)
            guest = background_state["snapshot"]["state"]
            if not (guest["keyboard"]["held"][0] or guest["game_ports"]["state"]["port1"]["Mouse"]["left_button"]):
                break
            assert monotonic() < deadline, "The background tab did not release its held keys and mouse buttons"
            page.wait_for_timeout(100)
        assert background_state["running"] and not background_state["pause_pending"], background_state
        page.keyboard.press("b")
        page.mouse.up()
        page.bring_to_front()
        page.wait_for_function("document.hasFocus()", timeout=30000)
        wait_for_playback(page)
        stale = capture_state(page, directory / "after-focus-loss.json")
        assert_play_controls(stale)
        assert stale["state"]["cck"] > background_state["cck"]
        capture_game(page)
        page.keyboard.up("a")
        set_pad_buttons(page)
        page.keyboard.down("a")
        set_pad_buttons(page, UP_BUTTON)
        wait_for_playback(page)
        fresh = capture_play_controls(page, directory / "after-recapture.json", up=True)
        assert fresh["state"]["cck"] > stale["state"]["cck"]
        page.keyboard.up("a")
        set_pad_buttons(page)
    finally:
        foreground.detach()
        background.detach()
        other_page.close()


def check_fullscreen_release(page):
    page.mouse.click(640, 425, button="middle")
    page.wait_for_function("!document.pointerLockElement", timeout=30000)
    click(page, "Game Fullscreen")
    page.wait_for_function("document.fullscreenElement !== null", timeout=30000)
    capture_game(page)
    fullscreen = observe_owner(page)
    page.evaluate("document.exitFullscreen()")
    page.wait_for_function("!document.fullscreenElement && !document.pointerLockElement", timeout=30000)
    wait_for_playback(page)
    windowed = observe_owner(page)
    assert windowed["running"] and windowed["generation"] == fullscreen["generation"]
    assert windowed["cck"] > fullscreen["cck"], "Game did not advance after leaving fullscreen"
    return {"fullscreen_cck": fullscreen["cck"], "windowed_cck": windowed["cck"]}


def check_help_routes(context, page, directory, game_help, *, compact):
    directory.mkdir()
    generation = page.evaluate("observedGeneration")
    if compact:
        game_panel = {"x": 8, "y": 635, "width": 600, "height": 150}
        saves_panel = {"x": 8, "y": 620, "width": 600, "height": 165}
        controls_panel = {"x": 8, "y": 611, "width": 600, "height": 145}
        game_close = (31, 601)
        saves_close = (31, 591)
        controls_close = (31, 573)
    else:
        game_panel = {"x": 768, "y": 70, "width": 280, "height": 385}
        saves_panel = controls_panel = {"x": 988, "y": 59, "width": 275, "height": 395}
        game_close = CONTROL_POINTS["Game Close Help"]
        saves_close = controls_close = CONTROL_POINTS["Session Close Help"]

    check_offline_help(context, page, "game-view", generation, directory, game_panel,
                       help_at=game_help, close_at=game_close)
    click(page, "Game & saves")
    check_offline_help(context, page, "game-and-saves", generation, directory, saves_panel,
                       help_at=CONTROL_POINTS["Session Help"], close_at=saves_close)
    click(page, "Controls")
    check_offline_help(context, page, "controls", generation, directory, controls_panel,
                       help_at=CONTROL_POINTS["Session Help"], close_at=controls_close)
    click(page, "Return to session")
    wait_gameplay_input(page, False)
    assert page.evaluate("observedGeneration") == generation


def check_game_controls_at_both_widths(context, page, directory, paused):
    generation = page.evaluate("observedGeneration")
    # Keep side placement in a short viewport so all three guides can scroll.
    page.set_viewport_size(WIDE_HELP_VIEWPORT)
    wait_for_gui_draw(page)
    check_help_routes(context, page, directory / "wide-help", WORKER_GAME_HELP, compact=False)
    outputs = page.evaluate("workerReport.outputs")
    page.set_viewport_size({"width": 800, "height": 800})
    wait_for_gui_draw(page)
    assert page.evaluate("workerReport.outputs") == outputs, "Game resize requested owner work"
    compact = directory / "compact"
    compact.mkdir()
    check_help_routes(context, page, directory / "compact-help", WORKER_GAME_HELP, compact=True)

    # Open the supported collapsed control panel and scroll to its progress actions.
    click(page, (65, 788))
    page.mouse.move(400, 745)
    page.mouse.wheel(0, 600)
    wait_for_gui_draw(page)
    page.screenshot(path=str(compact / "controls.png"))
    compact_state = capture_state(page, compact / "paused-controls.json")
    check_restored_state(compact_state, paused)

    page.set_viewport_size(VIEWPORT)
    wait_for_gui_draw(page)
    after_navigation = observe_owner(page)
    assert not after_navigation["running"] and after_navigation["generation"] == generation
    assert after_navigation["cck"] == paused["state"]["cck"]


def wait_quick_save(page, *, game_id=None):
    deadline = monotonic() + 30
    while monotonic() < deadline:
        if game_id is None:
            keys = browser_record(page, "progress", None)
            quick_keys = [key for key in keys if key[1] == "quick"]
            assert len(quick_keys) < 2, quick_keys
            key = next(iter(quick_keys), None)
        else:
            key = [game_id, "quick"]
        if key is not None:
            record = browser_record(page, "progress", key)
            if record is not None:
                return record
        page.wait_for_timeout(100)
    raise AssertionError("Quick Save did not publish a new capture")


def quick_save_label(screenshot, bounds):
    with Image.open(screenshot) as image:
        # Isolate the enabled label's dark glyphs from the light button and panel.
        ink = image.crop(bounds).convert("L").point(lambda value: value < 120, mode="1")
    label = ink.getbbox()
    assert label, f"No enabled Quick save label in {screenshot.name}"
    return ink.crop(label)


def check_production_progress(browser, url, directory):
    with observed_context(player_context(browser), directory) as context:
        errors = []
        page = start_page(context, url, errors)
        downloads = []
        unexpected_pickers = []
        page.on("download", lambda download: downloads.append(download.suggested_filename))

        def record_picker(chooser):
            unexpected_pickers.append(chooser.element.get_attribute("accept"))
            chooser.set_files([])

        wait_gameplay_input(page, True)
        page.keyboard.press("F5")
        wait_gameplay_input(page, False)
        page.on("filechooser", record_picker)

        worker = page.request.get(url + "machine_worker.js")
        glue = page.request.get(url + "index.js")
        assert worker.ok and glue.ok
        assert "browser_owner_observation.js" not in worker.text()
        assert "host_worker_observe" not in glue.text()
        assert "host_worker_arm_emulation_failure" not in glue.text()

        generation = page.evaluate("observedGeneration")
        layouts = (
            ("wide", "Quick load", (1069, 322, 1140, 343), True),
            ("compact", (126, 754), (20, 755, 98, 775), False),
        )
        click(page, "Quick save")
        quick_save_record = wait_quick_save(page)
        wide_label = None
        for width, quick_load, quick_save_bounds, running in layouts:
            if width == "compact":
                page.set_viewport_size({"width": 640, "height": 800})
                wait_for_gui_draw(page)
                click(page, (65, 788))
                page.mouse.move(400, 745)
                page.mouse.wheel(0, 600)
                wait_for_gui_draw(page)
            page.mouse.move(0, 0)
            wait_for_gui_draw(page)
            screenshot = directory / f"{width}-progress.png"
            page.screenshot(path=str(screenshot))
            label = quick_save_label(screenshot, quick_save_bounds)
            if width == "wide":
                wide_label = label
            else:
                # The only save is made in the wide toolbar. Both layouts show
                # its enabled control, and the compact toolbar loads that slot
                # while paused to cover the other execution state.
                assert label.size == wide_label.size and label.tobytes() == wide_label.tobytes(), (
                    "Compact toolbar did not display the enabled Quick save control"
                )
            if running:
                page.keyboard.press("F5")
                wait_gameplay_input(page, True)
            generation += 1
            click(page, quick_load)
            wait_generation(page, generation)
            wait_gameplay_input(page, running)
            if running:
                page.keyboard.press("F5")
            wait_gameplay_input(page, False)
            files = page.evaluate_handle("""() => {
                const transfer = new DataTransfer();
                transfer.items.add(new File(['retired input'], 'retired.rom'));
                transfer.items.add(new File(['retired input'], 'retired.adf'));
                transfer.items.add(new File(['retired input'], 'retired.json'));
                return transfer;
            }""")
            try:
                page.locator("#amiga_canvas").dispatch_event("drop", {"dataTransfer": files})
            finally:
                files.dispose()
            for shortcut in ("Control+s", "Meta+s", "Control+l", "Meta+l"):
                page.keyboard.press(shortcut)
                wait_for_gui_draw(page)
            assert page.evaluate("observedGeneration") == generation
            assert not page.evaluate("observedInput.mouse || observedInput.gamepads")
            assert wait_quick_save(page) == quick_save_record, f"Production {width} player replaced the quicksave"
            assert not downloads, f"Production {width} player requested downloads: {downloads}"
            assert not unexpected_pickers, f"Production {width} player opened a picker: {unexpected_pickers}"

        page.set_viewport_size(WIDE_HELP_VIEWPORT)
        wait_for_gui_draw(page)
        check_help_routes(context, page, directory / "wide-help", DEMO_GAME_HELP, compact=False)
        assert not errors and not page.evaluate("workerReport.failures"), errors
        return {"widths": ["wide", "compact"], "quick_save_width": "wide",
                "quick_load_while": {"wide": "running", "compact": "paused"},
                "downloads": downloads, "pickers": unexpected_pickers, "generation": generation}


def open_configuration(page):
    click(page, "Game & saves")
    click(page, "Controls")


def record_pause_binding(page, key, *, keyboard_joystick=False):
    click(page, (122, 252 if keyboard_joystick else 276))
    page.keyboard.press(key)
    wait_for_gui_draw(page)


def record_pad_button(page, control, button):
    click(page, control)
    set_pad_buttons(page, button)
    set_pad_buttons(page)


def edit_game_inputs(page):
    click(page, INPUT_POINTS["mouse sensitivity"])
    page.keyboard.press("Control+a")
    page.keyboard.type("2.0")
    page.keyboard.press("Enter")

    click(page, INPUT_POINTS["keyboard remapping"])
    click(page, INPUT_POINTS["add key override"])  # The editor initially selects Amiga Escape.
    page.keyboard.press("b")
    wait_for_gui_draw(page)
    click(page, INPUT_POINTS["keyboard remapping"])

    click(page, INPUT_POINTS["controller shortcuts"])
    record_pad_button(page, INPUT_POINTS["add controller shortcut"], MOUSE_RELEASE_BUTTON)
    click(page, INPUT_POINTS["controller shortcuts"])

    click(page, INPUT_POINTS["arrow keys mapping"])
    record_pad_button(page, INPUT_POINTS["controller up binding"], EDITED_UP_BUTTON)
    click(page, INPUT_POINTS["keyboard up binding"])
    page.keyboard.press("w")
    wait_for_gui_draw(page)
    click(page, INPUT_POINTS["arrow keys mapping"])


def check_mouse_movement(page, *, counts):
    # Pointer lock also delivers desktop motion to this canvas. Isolate the
    # measured event while keeping the real capture and guest input path.
    motion_guard = page.evaluate_handle("""() => {
        const canvas = document.getElementById('amiga_canvas');
        const guard = new AbortController();
        canvas.addEventListener('pointermove', event => {
            if (event.isTrusted) event.stopImmediatePropagation();
        }, {capture:true, signal:guard.signal});
        return guard;
    }""")
    try:
        # Let any input accepted before the guard reach the guest first.
        wait_for_playback(page)
        before = observe_owner(page)["snapshot"]["state"]["denise"]["joy0dat"]
        page.evaluate("""() => {
            const canvas = document.getElementById('amiga_canvas');
            canvas.dispatchEvent(new PointerEvent('pointermove', {movementX:8, movementY:0}));
        }""")
        wait_for_playback(page)
        after = observe_owner(page)["snapshot"]["state"]["denise"]["joy0dat"]
    finally:
        motion_guard.evaluate("guard => guard.abort()")
        motion_guard.dispose()
    assert ((after - before) & 0xFF) == counts, f"Amiga mouse X changed from {before} to {after}"
    assert after >> 8 == before >> 8, "Horizontal movement changed the Amiga mouse Y counter"


def check_edited_inputs(page, directory):
    capture_game(page)
    check_mouse_movement(page, counts=16)
    page.keyboard.down("b")
    set_pad_buttons(page, UP_BUTTON)
    wait_for_playback(page)
    previous = observe_owner(page)["snapshot"]["state"]
    assert previous["game_ports"]["state"]["port2"]["Joystick"]["direction_contacts"] == 0
    set_pad_buttons(page, EDITED_UP_BUTTON)
    wait_for_playback(page)
    edited = capture_state(page, directory / "edited-guest-inputs.json")["state"]
    held = edited["keyboard"]["held"]
    assert held[AMIGA_ESCAPE // 64] & (1 << (AMIGA_ESCAPE % 64)), "Host B did not press Amiga Escape"
    assert not held[0] & (1 << 0x35), "The unedited Amiga B mapping remained active"
    assert edited["game_ports"]["state"]["port2"]["Joystick"]["direction_contacts"] == 1
    page.keyboard.up("b")
    set_pad_buttons(page, MOUSE_RELEASE_BUTTON)
    page.wait_for_function("!document.pointerLockElement", timeout=30000)
    assert observe_owner(page)["running"], "The controller shortcut paused Game instead of releasing the mouse"
    set_pad_buttons(page)


def owner_is_paused(page, generation, *, speed):
    deadline = monotonic() + 30
    while True:
        owner = observe_owner(page)
        assert owner["generation"] == generation, owner["generation"]
        if not owner["running"] and not owner["pause_pending"]:
            break
        assert monotonic() < deadline, "The owner did not settle paused"
        page.wait_for_timeout(50)
    assert owner["speed"] == speed, owner["speed"]
    return owner


def wait_preferences(page, *, previous=None):
    deadline = monotonic() + 30
    while monotonic() < deadline:
        candidate = browser_record(page, "preferences", CONTROL_GAME)
        if candidate is not None and candidate != previous:
            return candidate
        page.wait_for_timeout(100)
    raise AssertionError("Save did not commit the edited input")


def check_keyboard_joystick(page):
    for key, contacts in (("ArrowUp", 0), ("w", 1)):
        page.keyboard.down(key)
        wait_for_playback(page)
        state = observe_owner(page)["snapshot"]["state"]["game_ports"]["state"]
        assert state["port2"]["Joystick"]["direction_contacts"] == contacts, (key, state["port2"])
        page.keyboard.up(key)


def switch_to_keyboard(page, preferences, generation):
    page.evaluate("playerPad.pad.connected = false")
    set_pad_buttons(page)
    open_configuration(page)
    click(page, INPUT_POINTS["joystick source"])
    click(page, INPUT_POINTS["keyboard source"])
    click(page, "Configuration Save")
    changed = wait_preferences(page, previous=preferences)
    assert json.loads(changed)["controls"]["ports"][1] == {
        "device": "Joystick", "source": {"Keyboard": "arrows"},
    }
    click(page, "Return to session")
    owner_is_paused(page, generation, speed=2.0)
    page.keyboard.press("F7")
    wait_gameplay_input(page, True)
    check_keyboard_joystick(page)
    page.keyboard.press("F7")
    wait_gameplay_input(page, False)
    return changed


def check_configuration_round_trip(page, directory, generation):
    # Apply a live speed change and capture progress under the configured input
    # mapping before editing it. Loading that progress must keep later edits.
    assert owner_is_paused(page, generation, speed=1.0)
    click(page, (505, 17))
    initial = owner_is_paused(page, generation, speed=2.0)
    page.keyboard.press("F6")
    quick = wait_quick_save(page, game_id=CONTROL_GAME)
    assert json.loads(quick["document"])["state"]["cck"] == initial["cck"]
    assert browser_record(page, "preferences", CONTROL_GAME) is None

    # Cancel returns to the same paused machine with the compiled binding active.
    click(page, "Game Resume")
    wait_gameplay_input(page, True)
    capture_game(page)
    check_mouse_movement(page, counts=8)
    page.mouse.click(640, 425, button="middle")
    page.wait_for_function("!document.pointerLockElement", timeout=30000)
    before_help = observe_owner(page)
    click(page, WORKER_GAME_HELP)
    still_running = observe_owner(page)
    assert still_running["running"] and still_running["generation"] == generation
    assert still_running["cck"] > before_help["cck"]
    click(page, GAME_OPEN_CONTROLS)
    page.wait_for_function("!document.pointerLockElement", timeout=30000)
    wait_gameplay_input(page, False)
    editing = owner_is_paused(page, generation, speed=2.0)
    assert editing["cck"] > initial["cck"]
    editor_top = {"x": 8, "y": 30, "width": 280, "height": 100}
    shortcut_editor = page.screenshot(clip=editor_top)
    record_pause_binding(page, "F7")
    click(page, "Configuration Cancel")
    click(page, "Return to session")
    cancelled = owner_is_paused(page, generation, speed=2.0)
    assert cancelled["cck"] == editing["cck"]
    assert browser_record(page, "preferences", CONTROL_GAME) is None
    page.keyboard.press("F7")
    wait_for_gui_draw(page)
    assert owner_is_paused(page, generation, speed=2.0)["cck"] == editing["cck"]
    click(page, "Game Resume")
    wait_gameplay_input(page, True)
    wait_for_playback(page)
    page.keyboard.press("F5")
    wait_gameplay_input(page, False)

    before_edit = owner_is_paused(page, generation, speed=2.0)
    open_configuration(page)
    assert page.screenshot(clip=editor_top) == shortcut_editor, "Open controls did not open the editor"
    record_pause_binding(page, "F7")
    edit_game_inputs(page)
    page.screenshot(path=str(directory / "edited-configuration.png"))
    click(page, "Configuration Save")
    preferences = wait_preferences(page)
    committed = json.loads(preferences)
    host = committed["controls"]["host"]
    assert host["frontend"]["pause"] == "F7"
    assert host["mouse_sensitivity"] == 2.0
    assert [guest for _, guest in host["keyboard"]] == [AMIGA_ESCAPE]
    assert {"identity": PAD_IDENTITY, "button": MOUSE_RELEASE_BUTTON, "action": "Release"} in host["gamepad_shortcuts"]
    arrows = next(mapping for mapping in committed["mappings"] if mapping["id"] == "arrows")
    assert arrows["keys"][0] == 0x11 and arrows["buttons"][0] == EDITED_UP_BUTTON
    click(page, "Return to session")
    assert owner_is_paused(page, generation, speed=2.0)["cck"] == before_edit["cck"]
    page.keyboard.press("F5")
    wait_for_gui_draw(page)
    assert owner_is_paused(page, generation, speed=2.0)["cck"] == before_edit["cck"]

    page.keyboard.press("F7")
    wait_gameplay_input(page, True)
    page.keyboard.press("F9")
    generation += 1
    wait_generation(page, generation)
    wait_gameplay_input(page, True)
    wait_for_playback(page)
    check_edited_inputs(page, directory)
    page.keyboard.press("F7")
    wait_gameplay_input(page, False)
    restored = owner_is_paused(page, generation, speed=2.0)
    assert restored["cck"] > initial["cck"]
    assert page.evaluate("localStorage.getItem('player_configurations')") == STORED_CONFIGURATIONS
    preferences = switch_to_keyboard(page, preferences, generation)

    open_configuration(page)
    record_pause_binding(page, "F8", keyboard_joystick=True)
    click(page, "Configuration Cancel")
    click(page, "Return to session")
    assert browser_record(page, "preferences", CONTROL_GAME) == preferences

    # Reopen with the quick slot present and start from the compiled drives.
    # The new page starts at normal speed and reads the committed input edits.
    page.reload()
    page.locator("#amiga_canvas").wait_for()
    wait_for_gui_draw(page)
    assert browser_record(page, "preferences", CONTROL_GAME) == preferences
    click(page, (32, 68))
    wait_gameplay_input(page, True)
    check_keyboard_joystick(page)
    page.keyboard.press("F7")
    wait_gameplay_input(page, False)
    reopened = owner_is_paused(page, page.evaluate("observedGeneration"), speed=1.0)
    assert reopened["snapshot"]["header"]["association"]["game_id"] == CONTROL_GAME
    return {"pause_binding": "F7", "mouse_sensitivity": 2.0, "joystick_source": "keyboard",
            "cancelled_cck": cancelled["cck"], "restored_speed": restored["speed"],
            "reopened_speed": reopened["speed"], "reopened_preferences_match": True}


def check_other_game_preferences(page, url):
    if urlparse(page.url).netloc != urlparse(url).netloc:
        return {"status": "not_run", "reason": "The supplied observation package has a separate origin"}
    original = browser_record(page, "preferences", CONTROL_GAME)
    page.goto(url)
    wait_gameplay_input(page, True)
    page.locator("#amiga_canvas").focus()
    page.keyboard.press("F7")
    wait_for_playback(page)
    page.keyboard.press("F5")
    wait_gameplay_input(page, False)
    assert browser_record(page, "preferences", VIDEO_GAME) is None
    assert browser_record(page, "preferences", CONTROL_GAME) == original
    return {"status": "passed", "game": VIDEO_GAME, "pause_binding": "F5"}


def reload_preferences(page, expected):
    # Reload through Chromium's normal save-on-unload and startup path.
    page.reload()
    wait_gameplay_input(page, True)
    wait_for_gui_draw(page)
    saved = page.evaluate("localStorage.getItem('app')")
    assert saved == f"(game_appearance:{expected})", saved
    return saved


def preference_context(browser, url, preferences, *, color_scheme):
    origin = urlparse(url)
    storage = {"cookies": [], "origins": [{
        "origin": f"{origin.scheme}://{origin.netloc}",
        "localStorage": [{"name": "app", "value": preferences}],
    }]}
    context = browser.new_context(
        viewport=VIEWPORT, device_scale_factor=VIEWPORT_DEVICE_SCALE_FACTOR,
        color_scheme=color_scheme, storage_state=storage,
    )
    observe_player_context(context)
    return context


def check_flat_preferences(browser, url, directory):
    """Migrate the original shared theme and scale to the Player."""
    with observed_context(preference_context(browser, url, FLAT_PREFERENCES, color_scheme="light"),
                          directory) as context:
        errors = []
        page = start_page(context, url, errors)
        assert displayed_colors(page, PANEL_SAMPLE) == ["0,85,170"], "Expected the saved Workbench palette"
        migrated = reload_preferences(page, "(theme:ClassicWorkbench,theme_selected:true,screen_scale:One,zoom_factor:1.0)")
        assert displayed_colors(page, PANEL_SAMPLE) == ["0,85,170"], "Workbench palette changed after reload"
        assert not errors and not page.evaluate("workerReport.failures"), errors
        return {"saved_preferences": migrated, "panel_rgb": "0,85,170"}


def check_nested_preferences(browser, url, directory):
    """Retain the saved Game appearance when removing the Studio preferences."""
    preferences = NESTED_PREFERENCES.format(appearance=SAVED_GAME_APPEARANCE)
    with observed_context(preference_context(browser, url, preferences, color_scheme="dark"),
                          directory) as context:
        errors = []
        page = start_page(context, url, errors)
        wait_gameplay_input(page, True)
        wait_for_playback(page)
        assert displayed_colors(page, PANEL_SAMPLE) == ["238,242,246"], "Expected the saved Light palette"
        at_saved_zoom = check_half_scale(page)
        saved = reload_preferences(page, SAVED_GAME_APPEARANCE)
        wait_for_playback(page)
        assert check_half_scale(page) == at_saved_zoom, "Interface zoom changed after reload"

        page.locator("#amiga_canvas").focus()
        page.keyboard.press("Control+0")
        wait_for_gui_draw(page)
        assert displayed_colors(page, PANEL_SAMPLE) == ["238,242,246"], "Expected the saved Light palette"
        normal_zoom = check_half_scale(page)
        assert normal_zoom > at_saved_zoom, "Restoring 100% zoom did not narrow the Game control panel"
        worker_failures = page.evaluate("workerReport.failures")
        assert not errors and not worker_failures, (errors, worker_failures)
        return {"saved_preferences": saved, "panel_rgb": "238,242,246", "picture_width": 360}


def check_half_scale(page):
    # Locate both physical edges of the centered, solid-color guest picture.
    png = page.screenshot(clip={"x": 0, "y": 445, "width": 1280, "height": 1})
    with Image.open(BytesIO(png)) as image:
        row = list(image.convert("RGB").getdata())
    middle = 500
    bezel = (15, 16, 20)
    picture = row[middle]
    assert picture not in (bezel, (238, 242, 246)), picture
    left = next((x for x in range(middle, 0, -1) if row[x - 1] != picture), 0)
    right = next((x for x in range(middle, len(row)) if row[x] != picture), len(row))
    assert right - left == 360, f"Half of the 720-pixel PAL picture: observed {right - left} pixels"
    assert row[left - 1] == row[right] == bezel, (row[left - 1], row[right])
    return left


def check_game_controls(browser, url, directory, other_game_url):
    """Keep playing through old Studio controls and preserve the saved assignment."""
    with observed_context(browser.new_context(
        viewport=VIEWPORT, device_scale_factor=VIEWPORT_DEVICE_SCALE_FACTOR,
        color_scheme="dark", accept_downloads=True,
    ), directory) as context:
        observe_player_context(context)
        install_legacy_player_inputs(context, url)
        errors = []
        page = start_page(context, url, errors)
        assert page.title() == APPLICATION_TITLE
        wait_gameplay_input(page, True)
        generation = page.evaluate("observedGeneration")
        assert displayed_colors(page, PANEL_SAMPLE) == ["22,27,34"], "Expected the saved Dark palette"
        assert observe_owner(page)["snapshot"]["header"]["association"]["game_id"] == CONTROL_GAME

        capture_game(page)
        page.mouse.down()
        page.keyboard.down("a")
        wait_for_playback(page)
        running = capture_play_controls(page, directory / "before-f12.json", mouse=True)
        page.keyboard.press("F12")
        wait_for_playback(page)
        after_f12 = capture_state(page, directory / "after-f12.json")
        assert after_f12["state"]["cck"] > running["state"]["cck"]
        assert_play_controls(after_f12, key=True, mouse=True)
        assert page.evaluate("document.hasFocus() && document.pointerLockElement?.id === 'amiga_canvas'")

        set_pad_buttons(page, DEBUG_BUTTON)
        wait_for_playback(page)
        after_debug = capture_state(page, directory / "after-debug-button.json")
        assert after_debug["state"]["cck"] > after_f12["state"]["cck"]
        assert_play_controls(after_debug, key=True, mouse=True)
        assert page.evaluate("document.hasFocus() && document.pointerLockElement?.id === 'amiga_canvas'")
        wait_generation(page, generation)
        page.keyboard.up("a")
        page.keyboard.down("a")
        set_pad_buttons(page, DEBUG_BUTTON, UP_BUTTON)
        wait_for_playback(page)
        capture_play_controls(page, directory / "following-input.json", up=True, mouse=True)

        check_focus_loss(context, page, directory)
        fullscreen = check_fullscreen_release(page)
        page.keyboard.press("F5")
        wait_gameplay_input(page, False)
        page.wait_for_function("!document.pointerLockElement", timeout=30000)
        owner_is_paused(page, generation, speed=1.0)
        paused = capture_state(page, directory / "paused.json")
        assert paused["state"]["denise"]["frame_cursor"]["field_finished"]
        assert_play_controls(paused)

        page.keyboard.press("F12")
        wait_for_gui_draw(page)
        paused_f12 = capture_state(page, directory / "paused-after-f12.json")
        check_restored_state(paused_f12, paused)
        set_pad_buttons(page, DEBUG_BUTTON)
        paused_debug = capture_state(page, directory / "paused-after-debug.json")
        check_restored_state(paused_debug, paused)
        set_pad_buttons(page)
        assert page.evaluate("observedGeneration") == generation

        check_game_controls_at_both_widths(context, page, directory, paused)
        configuration = check_configuration_round_trip(page, directory, generation)
        worker_failures = page.evaluate("workerReport.failures")
        assert not errors and not worker_failures, (errors, worker_failures)
        other_preferences = check_other_game_preferences(page, other_game_url)
        worker_failures = page.evaluate("workerReport.failures")
        assert not errors and not worker_failures, (errors, worker_failures)
        return {"running_cck": running["state"]["cck"], "after_f12_cck": after_f12["state"]["cck"],
                "after_debug_cck": after_debug["state"]["cck"], "paused_cck": paused["state"]["cck"],
                "generation": generation, "configuration": configuration, "other_game_preferences": other_preferences,
                "focus_release_and_recapture": True, "fullscreen": fullscreen, "player_widths": ["wide", "compact"]}



# Keep the two realms' UTC readings stable. Playback uses the worker's live
# monotonic clock while the test can independently advance the GUI clock.
HELD_VIDEO_CLOCK = "Date.now = () => 1795958400123;\n"


def control_worker_video_ticks(route):
    response = route.fetch()
    source = response.text()
    # Stop between real worker ticks. The opt-in export reads actual field,
    # picture and command state after a tick. The JS wake carries none of it.
    replacements = {
        "let wasm;": """let wasm;
let videoGate = {id: 0, field: 12};
let videoHeld = false;
let videoTicks = 0;
const videoState = () => ({...JSON.parse(host_worker_observe_video()), ticks: videoTicks});
function videoGateReached(target, state) {
    return (target.field === undefined || state.field >= target.field)
        && (target.fieldFinished === undefined || state.field_finished === target.fieldFinished)
        && (target.pausePending === undefined || state.pause_pending === target.pausePending)
        && (target.running === undefined || state.running === target.running)
        && (target.requests === undefined || state.current_picture_requests >= target.requests)
        && (target.pictures === undefined || state.picture_count >= target.pictures);
}""",
        "    schedule++;": """    schedule++;
    if (videoHeld) return;
    videoTicks++;""",
        "        const delay = host_worker_tick();": """        const delay = host_worker_tick();
        if (videoGate && delay !== STOPPED) {
            const state = videoState();
            if (videoGateReached(videoGate, state)) {
                videoHeld = true;
                postMessage({type: 'test-video-state', id: videoGate.id, state});
                return;
            }
        }""",
        "        onmessage = event => {": """        onmessage = event => {
            if (event.data?.type === 'test-video-read') {
                postMessage({type: 'test-video-state', id: event.data.id, state: videoState()});
                return;
            }
            if (event.data?.type === 'test-video-advance') {
                videoGate = event.data.target && {...event.data.target, id: event.data.id};
                videoHeld = false;
                tick();
                return;
            }""",
    }
    for marker, replacement in replacements.items():
        assert source.count(marker) == 1, f"Worker scheduling boundary changed at {marker!r}"
        source = source.replace(marker, replacement)
    route.fulfill(response=response, body=(
        'import {host_worker_observe_video} from "./index.js";\n' + HELD_VIDEO_CLOCK + source
    ))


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


def wait_video_state(page, request):
    page.wait_for_function("id => id in videoStates", arg=request, timeout=30000, polling=20)
    return page.evaluate("id => videoStates[id]", request)


def read_video_state(page):
    return wait_video_state(page, page.evaluate("sendVideoRequest('test-video-read')"))


def advance_held_worker(page, **target):
    request = page.evaluate("target => sendVideoRequest('test-video-advance', target)", target)
    return wait_video_state(page, request)


def draw_held_gui_frame(page):
    page.wait_for_function("hasHeldGuiFrame()", timeout=30000, polling=20)
    page.evaluate("drawOneHeldGuiFrame()")
    page.evaluate("waitForCompositor()")


def assert_displayed_marker(page, marker):
    displayed = displayed_center_colors(page)
    assert displayed == [marker_rgb(marker)], f"Expected ROM color for marker {marker}, saw {displayed}"


def assert_publication(state, field, count, depth):
    assert state["field"] == field, state
    assert state["picture_field"] == field, state
    assert state["picture_count"] == count and state["picture_depth"] == depth, state
    assert state["picture_cck"] == state["cck"], state


def check_latest_eligible_picture(page, initial, initial_marker):
    first, second = initial["field"] + 1, initial["field"] + 2
    initial_count = initial["picture_count"]
    a = advance_held_worker(page, field=first)
    assert_publication(a, first, initial_count + 1, 1)
    b = advance_held_worker(page, field=second)
    assert_publication(b, second, initial_count + 2, 2)
    skipped = advance_held_worker(page, field=second + 3)
    assert skipped["field"] == second + 3 and skipped["cck"] > b["cck"], skipped
    assert skipped["picture_count"] == b["picture_count"] and skipped["picture_depth"] == 2, skipped
    assert skipped["picture_field"] == second, skipped
    assert_displayed_marker(page, initial_marker)

    draw_held_gui_frame(page)
    assert_displayed_marker(page, initial_marker + 2)
    drained = read_video_state(page)
    assert drained["picture_depth"] == 0 and drained["cck"] == skipped["cck"], drained

    recovered = advance_held_worker(page, field=skipped["field"] + 1)
    assert_publication(recovered, skipped["field"] + 1, b["picture_count"] + 1, 1)
    assert_displayed_marker(page, initial_marker + 2)
    draw_held_gui_frame(page)
    assert_displayed_marker(page, initial_marker + 6)
    return recovered, {"A": first, "B": second, "fields_while_full": [second + 1, skipped["field"]],
                       "ccks_while_full": [b["cck"], skipped["cck"]], "recovered_field": recovered["field"]}


def check_drive_activity_after_skipped_fields(page, recovered, marker_offset):
    # Sample the DF0 light between its label and dropdown at the player viewport.
    clip = {"x": 1096, "y": 70, "width": 32, "height": 18}
    idle_color, active_color = "46,54,70", "52,211,153"
    selection = DRIVE_SELECTION_FIELD + marker_offset
    seek = DRIVE_SEEK_FIELD + marker_offset
    assert recovered["field"] <= selection, recovered

    # Leave DF0 at its idle color while the next two pictures occupy both slots.
    current = recovered
    while current["field"] < selection:
        current = advance_held_worker(page, field=current["field"] + 1)
        draw_held_gui_frame(page)
    assert_displayed_marker(page, DRIVE_SELECTION_FIELD)

    # Hold the GUI clock while taking screenshots. Worker time remains live.
    page.evaluate("freezeGuiClock()")
    selected = displayed_colors(page, clip)
    assert idle_color in selected and active_color not in selected, (
        f"Expected idle after selecting empty DF0, saw {selected}"
    )

    b = advance_held_worker(page, field=seek - 1)
    assert_publication(b, seek - 1, current["picture_count"] + 2, 2)
    active_owner = advance_held_worker(page, field=seek + 1)
    assert active_owner["field"] == seek + 1 and active_owner["cck"] > b["cck"], active_owner
    assert active_owner["drive_activity"] > b["drive_activity"], (b, active_owner)
    assert active_owner["status_events"] > b["status_events"], (b, active_owner)
    assert active_owner["picture_count"] == b["picture_count"] and active_owner["picture_depth"] == 2, active_owner
    assert displayed_colors(page, clip) == selected, "DF0 changed while GUI frames were held"
    draw_held_gui_frame(page)
    assert_displayed_marker(page, DRIVE_SEEK_FIELD - 1)
    active = displayed_colors(page, clip)
    assert active_color in active, f"An owner-only status should light DF0 after the skipped seek field: {active}"

    # The light can expire while the worker is still held at the same CCK.
    page.evaluate("advanceGuiClock(200)")
    draw_held_gui_frame(page)
    expired = displayed_colors(page, clip)
    assert expired == selected, f"DF0 did not return to its idle appearance: {expired}"
    expired_owner = read_video_state(page)
    for key in ("cck", "ticks", "picture_count", "status_events"):
        assert expired_owner[key] == active_owner[key], (key, active_owner, expired_owner)

    quiet = advance_held_worker(page, field=seek + 2)
    assert_publication(quiet, seek + 2, b["picture_count"] + 1, 1)
    draw_held_gui_frame(page)
    # The ROM writes this marker only after confirming TRACK0 changed and DF0
    # stayed selected and empty.
    assert_displayed_marker(page, DRIVE_SEEK_FIELD + 2)
    page.evaluate("unfreezeGuiClock()")
    return quiet, {"seek_field": seek, "first_resumed_field": b["field"],
                   "next_published_field": quiet["field"], "active_rgb": active_color, "idle_rgb": idle_color}


def check_pause_at_marked_field(page, previous):
    old_marker = DRIVE_SEEK_FIELD + 2
    partial = advance_held_worker(page, field=previous["field"], fieldFinished=False)
    assert partial["field"] == previous["field"] and partial["cck"] > previous["cck"], partial
    assert partial["running"] and not partial["pause_pending"], partial
    assert (partial["d2"] & 0xFFFF) == FIRST_FIELD_COLOR + old_marker + 1, partial

    page.locator("#amiga_canvas").focus()
    page.keyboard.press("F5")
    draw_held_gui_frame(page)
    acknowledged = advance_held_worker(page, pausePending=True)
    assert acknowledged["running"] and acknowledged["field"] == partial["field"], acknowledged
    assert acknowledged["pause_replies"] == partial["pause_replies"] + 1, acknowledged
    assert acknowledged["pause_reply_pending"] is True, acknowledged
    draw_held_gui_frame(page)
    after_acknowledgement = read_video_state(page)
    requests = partial["current_picture_requests"]
    assert after_acknowledgement["current_picture_requests"] == requests, after_acknowledgement
    assert not after_acknowledgement["queued_current_picture"], after_acknowledgement
    assert_displayed_marker(page, old_marker)

    stopped = advance_held_worker(page, running=False)
    assert stopped["field_finished"] and stopped["field"] == partial["field"] + 1, stopped
    assert not stopped["pause_pending"] and stopped["cck"] > acknowledged["cck"], stopped
    assert stopped["status_events"] > acknowledged["status_events"], (acknowledged, stopped)
    assert stopped["last_status_running"] is False, stopped
    assert stopped["picture_count"] == partial["picture_count"], stopped
    assert stopped["current_picture_requests"] == requests, stopped
    assert_displayed_marker(page, old_marker)
    draw_held_gui_frame(page)
    wait_gameplay_input(page, False)
    submitted = read_video_state(page)
    assert submitted["queued_current_picture"], submitted
    assert_displayed_marker(page, old_marker)

    published = advance_held_worker(page, requests=requests + 1, pictures=stopped["picture_count"] + 1)
    assert_publication(published, stopped["field"], stopped["picture_count"] + 1, 1)
    assert published["current_picture_requests"] == requests + 1, published
    assert published["current_picture_cck"] == published["cck"] == stopped["cck"], published
    assert_displayed_marker(page, old_marker)
    draw_held_gui_frame(page)
    assert_displayed_marker(page, old_marker + 1)

    # Restore natural scheduling before checking idle. Eframe continues to
    # receive animation callbacks, but should perform no more WebGL draws.
    page.evaluate("resumeVideoWorker(); releaseGuiFrames();")
    page.wait_for_timeout(300)
    idle = read_video_state(page)
    draws = page.evaluate("videoDraws")
    assert draws > 0, "The WebGL draw observer did not see the Player"
    page.wait_for_timeout(300)
    later = read_video_state(page)
    assert idle == later, (idle, later)
    assert later["cck"] == stopped["cck"] and later["current_picture_requests"] == requests + 1, later
    assert page.evaluate("videoDraws") == draws, "The settled Player continued repainting"
    assert_displayed_marker(page, old_marker + 1)
    return {"pause_ack_cck": acknowledged["cck"], "stopped_cck": stopped["cck"],
            "stopped_field": stopped["field"], "picture_cck": published["picture_cck"],
            "picture_requests": later["current_picture_requests"] - requests}


def check_latest_video_after_window_resumes(browser, url, directory):
    """Present the newest picture and retained drive activity after a GUI hold."""
    with observed_context(player_context(browser), directory) as context:
        errors = []
        context.route("**/machine_worker.js", control_worker_video_ticks)
        context.add_init_script(HELD_VIDEO_CLOCK)
        context.add_init_script("""
            const VideoWorker = Worker;
            let videoRequestId = 0;
            window.videoStates = {};
            window.Worker = class extends VideoWorker {
                constructor(url, options) {
                    super(url, options);
                    if (!new URL(url, location.href).pathname.endsWith('/machine_worker.js')) return;
                    window.videoWorker = this;
                    this.addEventListener('message', event => {
                        if (event.data.type === 'test-video-state') videoStates[event.data.id] = event.data.state;
                    });
                }
            };
            window.sendVideoRequest = (type, target) => {
                const id = ++videoRequestId;
                videoWorker.postMessage({type, id, target});
                return id;
            };
            window.resumeVideoWorker = () => sendVideoRequest('test-video-advance', null);
            const request = window.requestAnimationFrame.bind(window);
            const pending = [];
            let held = false;
            const realNow = performance.now.bind(performance);
            let guiTime;
            let guiTimeOffset = 0;
            performance.now = () => guiTime ?? (realNow() + guiTimeOffset);
            window.freezeGuiClock = () => { guiTime = performance.now(); };
            window.advanceGuiClock = elapsed => { guiTime += elapsed; };
            window.unfreezeGuiClock = () => {
                guiTimeOffset = Math.max(guiTimeOffset, guiTime - realNow());
                guiTime = undefined;
            };
            window.requestAnimationFrame = callback => request(time => {
                if (held) pending.push(callback);
                else callback(time);
            });
            window.holdGuiFrames = () => { held = true; };
            window.releaseGuiFrames = () => {
                held = false;
                for (const callback of pending.splice(0)) request(callback);
            };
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
            window.videoDraws = 0;
            for (const context of [WebGLRenderingContext, WebGL2RenderingContext]) {
                const draw = context.prototype.drawElements;
                context.prototype.drawElements = function (...args) {
                    if (this.canvas.id === 'amiga_canvas') videoDraws++;
                    return draw.apply(this, args);
                };
            }
        """)
        page = start_page(context, url, errors)
        wait_gameplay_input(page, True)
        warmup = wait_video_state(page, 0)
        assert warmup["field"] == 12, warmup
        page.evaluate("waitForCompositor()")
        page.evaluate("holdGuiFrames()")
        draw_held_gui_frame(page)
        drained = read_video_state(page)
        assert drained["picture_depth"] == 0, drained

        # The ROM changes D2 once at the top of each new field, before any
        # visible row. Read it partway into the field after this publication.
        # The preceding field must show the preceding literal ROM color.
        seed = advance_held_worker(page, field=warmup["field"] + 1)
        assert_publication(seed, warmup["field"] + 1, drained["picture_count"] + 1, 1)
        draw_held_gui_frame(page)
        initial_state = advance_held_worker(page, field=seed["field"], fieldFinished=False)
        assert initial_state["field"] == seed["field"] and initial_state["cck"] > seed["cck"], initial_state
        assert initial_state["picture_depth"] == 0 and initial_state["picture_count"] == seed["picture_count"], initial_state
        first_marker = (initial_state["d2"] & 0xFFFF) - FIRST_FIELD_COLOR - 1
        assert 0 <= first_marker <= seed["field"] + 1, initial_state
        initial = displayed_center_colors(page)
        assert initial == [marker_rgb(first_marker)], (first_marker, initial)

        recovered, video = check_latest_eligible_picture(page, initial_state, first_marker)
        quiet, drive_activity = check_drive_activity_after_skipped_fields(page, recovered, seed["field"] - first_marker)
        paused = check_pause_at_marked_field(page, quiet)
        worker_failures = page.evaluate("workerReport.failures")
        assert not errors and not worker_failures, (errors, worker_failures)
        return {"initial_marker": first_marker, "initial_rgb": initial, "video": video,
                "drive_activity": drive_activity, "pause": paused}


def observe_worker_failures(context):
    context.add_init_script("""(() => {
        const ObservedWorker = Worker;
        window.failureReport = {created: 0, outputs: 0, messages: [], terminations: 0};
        window.Worker = class extends ObservedWorker {
            constructor(url, options) {
                super(url, options);
                failureReport.created++;
                if (new URL(url, location.href).pathname.endsWith('/machine_worker.js')) {
                    window.armEmulationFailure = () => this.postMessage({type: 'arm-emulation-failure'});
                }
                this.addEventListener('message', ({data}) => {
                    if (data.type === 'output') failureReport.outputs++;
                    else if (data.type !== 'owner-observation') failureReport.messages.push(data);
                });
            }
            terminate() {
                failureReport.terminations++;
                return super.terminate();
            }
        };
    })();""")


def failed_worker_report(page):
    page.wait_for_function("failureReport.terminations === 1", timeout=30000)
    report = page.evaluate("failureReport")
    assert report["created"] == 1
    assert not any(item["type"] in ("stopped", "unexpected_cleanup") for item in report["messages"]), report
    page.keyboard.press("F5")
    page.wait_for_timeout(300)
    assert page.evaluate("failureReport") == report, "The failed worker produced more events or restarted"
    return report


def observe_worker_cleanup(source):
    marker = "wasm.__wbindgen_thread_destroy();"
    assert source.count(marker) == 1, "Worker cleanup boundary changed"
    return source.replace(marker, "postMessage({type: 'unexpected_cleanup'});\n            " + marker)


def check_failure_delivery(browser, url, output, screenshot):
    """Inject a JavaScript trap and check which diagnostic reaches the page."""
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
            route.fulfill(response=response, body=observe_worker_cleanup(source))

        context.route("**/machine_worker.js", fail_first_tick)
        observe_worker_failures(context)
        page = context.new_page()
        errors, console = [], []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.on("console", lambda message: console.append(message.text) if message.type == "error" else None)
        page.goto(url)
        report = failed_worker_report(page)
        assert report["outputs"] == 0, report
        assert report["messages"] == [{"type": "failed", "message": diagnostic}], report
        assert console.count(diagnostic) == 1, console
        assert not errors, errors
        if screenshot:
            page.screenshot(path=str(screenshot))
        return {"injection_boundary": "JavaScript pre-trap diagnostic storage", "report": report,
                "page_errors": errors}


def check_rust_failure(browser, url, output, screenshot):
    """Arm a Rust fault after the guest is running and interrupt its next advancing slice."""
    with observed_context(player_context(browser), output) as context:
        def inject_fault_control(route):
            response = route.fetch()
            source = response.text()
            marker = "            if (replyToOwnerObservation(event.data)) return;"
            assert source.count(marker) == 1, "Worker observation message handler changed"
            injection = """
            if (event.data?.type === 'arm-emulation-failure') {
                host_worker_arm_emulation_failure();
                return;
            }"""
            source = ('import {host_worker_arm_emulation_failure} from "./index.js";\n'
                      + source.replace(marker, marker + injection))
            route.fulfill(response=response, body=observe_worker_cleanup(source))

        context.route("**/machine_worker.js", inject_fault_control)
        observe_worker_failures(context)
        errors, console = [], []
        context.on("console", lambda message: console.append(message.text) if message.type == "error" else None)
        page = start_page(context, url, errors)
        wait_gameplay_input(page, True)
        first = observe_owner(page)
        wait_for_playback(page)
        running = observe_owner(page)
        assert running["running"] and running["cck"] > first["cck"], "Guest did not advance before arming the fault"
        assert running["snapshot"]["header"]["association"]["game_id"] == CONTROL_GAME
        assert running["snapshot"]["state"]["cpu"]["d"][0] == 0x2A, "Guest did not set its D0 marker"
        assert page.evaluate("failureReport.created === 1 && failureReport.terminations === 0")
        page.evaluate("armEmulationFailure()")
        report = failed_worker_report(page)
        assert len(report["messages"]) == 1, report
        [failure] = report["messages"]
        assert failure["type"] == "failed" and report["outputs"] >= 3, report
        message = failure["message"]
        trap = re.search(r"Browser verification fault in emulation advance \(CCK (\d+) to (\d+)\)", message)
        assert trap, report
        before, after = map(int, trap.groups())
        assert running["cck"] <= before < after, report
        assert console.count(message) == 1, console
        assert not errors, errors
        if screenshot:
            page.screenshot(path=str(screenshot))
        return {"boundary": "Rust emulation advance", "running_cck": running["cck"],
                "fault_slice_ccks": [before, after], "report": report, "page_errors": errors}



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--browser-executable")
    parser.add_argument("--visible", action="store_true", default=True, help="Open a Chromium window (default)")
    origin = parser.add_mutually_exclusive_group()
    origin.add_argument("--url")
    origin.add_argument("--dist", type=Path)
    parser.add_argument("--observation-dist", type=Path,
                        help="Use an existing observation package of the worker input fixture")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--rust-failure", action="store_true")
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
        require_distribution(
            dist,
            recovery=("Supply an existing release package to --dist, or run python tools/web.py build "
                      "and use --dist .agent/tmp/web-dist."),
        )
        application = serve_distribution(dist)
    if args.observation_dist is not None:
        require_distribution(
            args.observation_dist,
            recovery=("Supply an existing observation package of the worker input fixture to --observation-dist, "
                      "or omit --observation-dist to let this test build the fixture."),
        )
    with browser_test_output("browser-worker-runtime") as output:
        build_worker_games(output, observation=args.observation_dist)
        observation = (serve_distribution(args.observation_dist) if args.observation_dist is not None
                       else nullcontext(None))
        with (application as url, serve_distribution(output / "site") as fixture_url,
              observation as observation_url, sync_playwright() as playwright):
            browser = playwright.chromium.launch(
                **chromium_options(playwright.chromium, args.browser_executable, visible=args.visible),
            )
            try:
                results = run_cases(
                    browser, url, fixture_url, observation_url or fixture_url + "controls/",
                    output, args.output, args.rust_failure,
                )
            finally:
                browser.close()
    encoded = json.dumps(results, indent=2)
    if args.output:
        args.output.write_text(encoded, encoding="utf-8")
    print(encoded)


def run_cases(browser, url, fixture_url, observation_url, output, report, rust_failure):
    video_url = fixture_url + "video/"
    results = {
        "browser": browser.version,
        "cases": [
            check_startup(browser, url, False, output / "startup"),
            check_startup(browser, url, True, output / "delayed-startup"),
        ],
        "overlap_during_initialization": check_overlap_during_initialization(
            browser, observation_url, output / "overlap-during-initialization",
        ),
        "overlap_after_queue_space_returns": check_overlap_after_queue_space_returns(
            browser, observation_url, output / "overlap-after-queue-space",
        ),
        "game_controls": check_game_controls(browser, observation_url, output / "game-controls", video_url),
        "production_progress": check_production_progress(browser, url, output / "production-progress"),
        "nested_preferences": check_nested_preferences(browser, video_url, output / "nested-preferences"),
        "flat_preferences": check_flat_preferences(browser, video_url, output / "flat-preferences"),
        "unread_video": check_unread_video(browser, observation_url, output / "unread-video"),
        "latest_video_after_window_resumes": check_latest_video_after_window_resumes(
            browser, fixture_url + "video-observation/", output / "latest-video",
        ),
        "failure": check_failure_delivery(
            browser, url, output / "injected-failure", report.with_suffix(".png") if report else None,
        ),
    }
    if rust_failure:
        results["rust_failure"] = check_rust_failure(
            browser, observation_url, output / "rust-failure",
            report.with_name(report.stem + "-rust.png") if report else None,
        )
    else:
        results["rust_failure"] = {"status": "unverified", "option": "--rust-failure"}
    if report:
        captures = report.with_name(report.stem + "-help")
        for case, layout in (("game-controls", "wide-help"), ("game-controls", "compact-help"),
                             ("production-progress", "wide-help")):
            target = captures / case / layout
            target.mkdir(parents=True, exist_ok=True)
            for screenshot in (output / case / layout).glob("*.png"):
                copyfile(screenshot, target / screenshot.name)
    return results


if __name__ == "__main__":
    main()

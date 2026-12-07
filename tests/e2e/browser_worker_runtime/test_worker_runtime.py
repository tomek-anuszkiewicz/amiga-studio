"""Check Chromium Player controls, worker startup, video, drives and failures.

Run through Verify to build and serve the production and observation
distributions. Use --dist or --url for another production build or server.
Use --observation-dist for an existing test build and --browser-executable
to select an explicit Chromium executable.
With an explicit executable and no distribution or URL, the test uses the
existing server at http://127.0.0.1:8080/.
Use --rust-failure to also exercise a real Rust trap in the observation build.
"""

import argparse
from base64 import b64encode
from contextlib import nullcontext
import json
from pathlib import Path
from struct import pack
import sys
from urllib.parse import urlparse

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tests/e2e"))
sys.path.insert(0, str(ROOT / "crates/gui/tests"))

from browser_test_server import serve_distribution
from browser_support import (
    DIST, OBSERVATION_DIST, VIEWPORT_DEVICE_SCALE_FACTOR, browser_test_output, chromium_options, observed_context,
    require_distribution,
)
from browser_player_workflow import (
    APPLICATION_TITLE, VIEWPORT, check_offline_help, check_player_controls, check_restored_state,
    click, capture_state, observe_owner, observe_player_context, player_context, start_page,
    supply_kickstart, wait_for_gui_draw, wait_gameplay_input, wait_generation,
)


FIRST_FIELD_COLOR = 0xF00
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
        with page.expect_response(lambda response: urlparse(response.url).path.endswith("/gui_bg.wasm")) as wasm:
            document = page.goto(url)
        page.wait_for_function("workerReport.outputs > 0 || workerReport.failures.length > 0", timeout=30000)
        assert f"<title>{APPLICATION_TITLE}</title>" in document.text()
        assert page.title() == APPLICATION_TITLE
        check_player_controls(wasm.value.body())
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
            return WebAssembly.Module.exports(module).filter(
                item => /runtimeprobe|worker_observe/i.test(item.name));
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
        saved = capture_state(page, directory / "paused.json")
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
DEBUG_BUTTON = 8
UP_BUTTON = 12
STORED_NAME = "Previously saved A500"
UPDATED_NAME = "Renamed Player A500"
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
    f'(configurations:[(id:"standard",name:"{STORED_NAME}",preset:Standard1Mb,video:Pal,rom:"",'
    f'drives:(true,false,false,false),ports:((device:Mouse,source:SystemMouse),'
    f'(device:Joystick,source:Gamepad(identity:"{PAD_ID}:0:{PAD_NAME}",mapping:"arrows"))),'
    f'mouse_sensitivity:1.25,keyboard:[],frontend:(release:"",pause:"F5",save:"F6",load:"F9"),'
    f'gamepad_shortcuts:[(identity:"{PAD_ID}:0:{PAD_NAME}",button:{DEBUG_BUTTON},action:Debug)])],'
    'mappings:[(id:"arrows",name:"Arrow keys",keys:(76,77,79,78,49,50),buttons:(12,13,14,15,0,1),'
    'axes:(0,1),threshold:0.5),(id:"wasd",name:"WASD",keys:(17,33,32,34,38,39),buttons:(12,13,14,15,0,1),'
    'axes:(0,1),threshold:0.5)],selected:"standard",next_mapping_id:1)'
)


def install_legacy_player_inputs(context, url):
    # Supply the earlier storage format and a deterministic controller identity.
    # Production still polls navigator.getGamepads and routes its edges.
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
        const utc = Date.now();
        Date.now = () => utc;
        crypto.randomUUID = () => fixture.padId;
        const pad = {{
            index: 0, id: fixture.padName, connected: true, axes: [0, 0],
            buttons: Array.from({{length: 16}}, () => ({{pressed: false}})),
        }};
        window.playerPad = {{samples: 0, buttons: pad.buttons}};
        Object.defineProperty(navigator, 'getGamepads', {{value: () => {{
            playerPad.samples++;
            return [pad];
        }}}});
    }})();""")


def set_pad_buttons(page, *pressed):
    samples = page.evaluate("""pressed => {
        playerPad.buttons.forEach((button, index) => { button.pressed = pressed.includes(index); });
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
        page.keyboard.press("b")
        page.mouse.up()
        page.bring_to_front()
        page.wait_for_function("document.hasFocus()", timeout=30000)
        capture_game(page)
        wait_for_playback(page)
        stale = capture_state(page, directory / "after-focus-loss.json")
        assert_play_controls(stale)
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
        other_page.close()
        foreground.detach()


def check_game_controls_at_both_widths(context, page, directory, paused):
    check_offline_help(context, page, "Game", 2, directory,
                       {"x": 768, "y": 70, "width": 280, "height": 475})
    outputs = page.evaluate("workerReport.outputs")
    page.set_viewport_size({"width": 800, "height": 800})
    wait_for_gui_draw(page)
    assert page.evaluate("workerReport.outputs") == outputs, "Game resize requested owner work"
    compact = directory / "compact"
    compact.mkdir()
    compact_help = {"Game Help": (129, 17), "Game Close Help": (31, 597)}
    check_offline_help(context, page, "Game", 2, compact,
                       {"x": 8, "y": 635, "width": 600, "height": 150}, points=compact_help, below=True)

    # Open the supported collapsed control panel and scroll to its progress actions.
    click(page, (65, 788))
    page.mouse.move(400, 745)
    page.mouse.wheel(0, 600)
    wait_for_gui_draw(page)
    page.screenshot(path=str(compact / "controls.png"))
    compact_state = capture_state(page, compact / "paused-controls.json")
    check_restored_state(compact_state, paused)

    click(page, "Game Manual setup")
    click(page, "Configurations")
    compact_configuration_help = {"Configurations Help": (610, 12), "Configurations Close Help": (31, 573)}
    check_offline_help(context, page, "Configurations", 2, compact,
                       {"x": 8, "y": 611, "width": 600, "height": 145},
                       points=compact_configuration_help, below=True)
    page.set_viewport_size({"width": 1280, "height": 800})
    wait_for_gui_draw(page)
    check_offline_help(context, page, "Configurations", 2, directory,
                       {"x": 988, "y": 59, "width": 275, "height": 390})


def check_production_progress(browser, url, directory, rom):
    with observed_context(player_context(browser), directory) as context:
        errors = []
        page = start_page(context, url, errors)
        downloads = []
        unexpected_pickers = []
        page.on("download", lambda download: downloads.append(download.suggested_filename))

        def record_picker(chooser):
            unexpected_pickers.append(chooser.element.get_attribute("accept"))
            chooser.set_files([])

        supply_kickstart(page, rom)
        click(page, "Start")
        wait_generation(page, 2)
        wait_gameplay_input(page, True)
        page.keyboard.press("F5")
        wait_gameplay_input(page, False)
        page.on("filechooser", record_picker)

        worker = page.request.get(url + "machine_worker.js")
        glue = page.request.get(url + "gui.js")
        assert worker.ok and glue.ok
        assert "browser_owner_observation.js" not in worker.text()
        assert "host_worker_observe" not in glue.text()
        assert "host_worker_test_panic" not in glue.text()

        generation = 2
        layouts = (
            ("wide", (1119, 355), "Quick save", "Quick load"),
            ("compact", (72, 778), (50, 754), (126, 754)),
        )
        for width, former_import, quick_save, quick_load in layouts:
            if width == "compact":
                page.set_viewport_size({"width": 640, "height": 800})
                wait_for_gui_draw(page)
                click(page, (65, 788))
                page.mouse.move(400, 745)
                page.mouse.wheel(0, 600)
                wait_for_gui_draw(page)
            page.screenshot(path=str(directory / f"{width}-progress.png"))
            click(page, quick_save)
            generation += 1
            click(page, quick_load)
            wait_generation(page, generation)
            wait_gameplay_input(page, True)
            page.keyboard.press("F5")
            wait_gameplay_input(page, False)
            click(page, former_import)
            for shortcut in ("Control+s", "Meta+s", "Control+l", "Meta+l"):
                page.keyboard.press(shortcut)
                wait_for_gui_draw(page)
            assert page.evaluate("observedGeneration") == generation
            assert not page.evaluate("observedInput.mouse || observedInput.gamepads")
            assert not downloads, f"Production {width} player requested downloads: {downloads}"
            assert not unexpected_pickers, f"Production {width} player opened a picker: {unexpected_pickers}"

        assert not errors and not page.evaluate("workerReport.failures"), errors
        return {"widths": ["wide", "compact"], "downloads": downloads, "pickers": unexpected_pickers,
                "generation": generation}


def check_configuration_round_trip(page):
    click(page, "Configuration Name")
    page.keyboard.press("Control+a")
    page.keyboard.type(UPDATED_NAME)
    click(page, "Configuration Save")
    expected = STORED_CONFIGURATIONS.replace(STORED_NAME, UPDATED_NAME)
    assert page.evaluate("localStorage.getItem('player_configurations')") == expected
    # Compare the reopened name and ID fields against the same editor after Save.
    click(page, "Configurations")
    page.mouse.move(0, 0)
    wait_for_gui_draw(page)
    clip = {"x": 8, "y": 105, "width": 280, "height": 59}
    edited = page.screenshot(clip=clip)
    page.reload()
    wait_generation(page, 1)
    click(page, "Configurations")
    page.mouse.move(0, 0)
    wait_for_gui_draw(page)
    assert page.screenshot(clip=clip) == edited, "Configuration editor did not reopen the saved values"
    assert page.evaluate("localStorage.getItem('player_configurations')") == expected


def reload_preferences(page, expected):
    # Reload through Chromium's normal save-on-unload and startup path.
    page.reload()
    wait_generation(page, 1)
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

        # The Manual setup navigation border is at y=30 with 125% interface zoom.
        border = {"x": 850, "y": 30, "width": 8, "height": 1}
        assert displayed_colors(page, border) == ["208,208,208"], "Expected Manual setup at 125% zoom"
        saved = reload_preferences(page, SAVED_GAME_APPEARANCE)
        assert displayed_colors(page, border) == ["208,208,208"], "Interface zoom changed after reload"

        # Reset interface zoom to use the standard Manual setup controls.
        click(page, (348, 15))  # Return to session at 125% zoom.
        page.keyboard.press("Control+0")
        wait_for_gui_draw(page)
        click(page, "Game Manual setup")
        assert displayed_colors(page, border) == ["238,242,246"], "Expected Manual setup at 100% zoom"

        rom = directory / "appearance.rom"
        write_field_color_rom(rom)
        supply_kickstart(page, rom)
        click(page, "Start")
        wait_generation(page, 2)
        wait_gameplay_input(page, True)
        assert displayed_colors(page, PANEL_SAMPLE) == ["238,242,246"], "Expected the saved Light palette"
        wait_for_playback(page)
        check_half_scale(page)
        worker_failures = page.evaluate("workerReport.failures")
        assert not errors and not worker_failures, (errors, worker_failures)
        return {"saved_preferences": saved, "panel_rgb": "238,242,246", "picture_width": 360}


def check_half_scale(page):
    # Half of the 720-pixel PAL picture fits between the two inner bezel edges.
    picture = displayed_colors(page, {"x": 350, "y": 445, "width": 360, "height": 1})
    assert len(picture) == 1 and picture[0] not in {"15,16,20", "238,242,246"}, picture
    for edge in (349, 710):
        bezel = displayed_colors(page, {"x": edge, "y": 445, "width": 1, "height": 1})
        assert bezel == ["15,16,20"], f"Expected bezel beside the half-scale picture at x={edge}, saw {bezel}"


def check_game_controls(browser, url, directory):
    """Keep playing through old Studio controls and preserve the saved assignment."""
    with observed_context(browser.new_context(
        viewport=VIEWPORT, device_scale_factor=VIEWPORT_DEVICE_SCALE_FACTOR,
        color_scheme="dark", accept_downloads=True,
    ), directory) as context:
        observe_player_context(context)
        install_legacy_player_inputs(context, url)
        errors = []
        rom = directory / "game-controls.rom"
        write_field_color_rom(rom)
        page = start_page(context, url, errors)
        assert page.title() == APPLICATION_TITLE
        supply_kickstart(page, rom)
        click(page, "Start")
        wait_generation(page, 2)
        wait_gameplay_input(page, True)
        assert displayed_colors(page, PANEL_SAMPLE) == ["22,27,34"], "Expected the saved Dark palette"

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
        wait_generation(page, 2)
        page.keyboard.up("a")
        page.keyboard.down("a")
        set_pad_buttons(page, DEBUG_BUTTON, UP_BUTTON)
        wait_for_playback(page)
        capture_play_controls(page, directory / "following-input.json", up=True, mouse=True)

        check_focus_loss(context, page, directory)
        page.keyboard.press("F5")
        wait_gameplay_input(page, False)
        page.wait_for_function("!document.pointerLockElement", timeout=30000)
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
        assert page.evaluate("observedGeneration") == 2

        check_game_controls_at_both_widths(context, page, directory, paused)
        check_configuration_round_trip(page)
        worker_failures = page.evaluate("workerReport.failures")
        assert not errors and not worker_failures, (errors, worker_failures)
        return {"running_cck": running["state"]["cck"], "after_f12_cck": after_f12["state"]["cck"],
                "after_debug_cck": after_debug["state"]["cck"], "paused_cck": paused["state"]["cck"],
                "generation": 2, "configuration_preserved": True,
                "focus_release_and_recapture": True, "player_widths": ["wide", "compact"]}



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


def observe_worker_failures(context):
    context.add_init_script("""(() => {
        const ObservedWorker = Worker;
        window.failureReport = {created: 0, messages: [], terminations: 0};
        window.Worker = class extends ObservedWorker {
            constructor(url, options) {
                super(url, options);
                failureReport.created++;
                this.addEventListener('message', event => failureReport.messages.push(event.data));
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
        assert report["messages"] == [{"type": "failed", "message": diagnostic}], report
        assert console.count(diagnostic) == 1, console
        assert not errors, errors
        if screenshot:
            page.screenshot(path=str(screenshot))
        return {"injection_boundary": "JavaScript pre-trap diagnostic storage", "report": report,
                "page_errors": errors}


def check_rust_failure(browser, url, output, screenshot):
    """Trigger the Rust panic hook inside the observation worker's tick."""
    diagnostic = "Browser worker verification panic"
    with observed_context(browser.new_context(viewport={"width": 1280, "height": 800}), output) as context:
        def fail_first_tick(route):
            response = route.fetch()
            source = response.text()
            marker = "const delay = host_worker_tick();"
            assert source.count(marker) == 1, "Worker execution boundary changed"
            source = source.replace(marker, "const delay = host_worker_test_panic();")
            source = 'import {host_worker_test_panic} from "./gui.js";\n' + source
            route.fulfill(response=response, body=observe_worker_cleanup(source))

        context.route("**/machine_worker.js", fail_first_tick)
        observe_worker_failures(context)
        page = context.new_page()
        errors, console = [], []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.on("console", lambda message: console.append(message.text) if message.type == "error" else None)
        page.goto(url)
        report = failed_worker_report(page)
        assert len(report["messages"]) == 1, report
        [failure] = report["messages"]
        assert failure["type"] == "failed" and diagnostic in failure["message"], report
        message = failure["message"]
        assert console.count(message) == 1, console
        assert not errors, errors
        if screenshot:
            page.screenshot(path=str(screenshot))
        return {"boundary": "Rust panic hook and Wasm trap", "report": report, "page_errors": errors}



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--browser-executable")
    parser.add_argument("--visible", action="store_true", default=True, help="Open a Chromium window (default)")
    origin = parser.add_mutually_exclusive_group()
    origin.add_argument("--url")
    origin.add_argument("--dist", type=Path)
    parser.add_argument("--observation-dist", type=Path, default=OBSERVATION_DIST)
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
        require_distribution(dist)
        application = serve_distribution(dist)
    require_distribution(args.observation_dist)
    with browser_test_output("browser-worker-runtime") as output:
        with (application as url, serve_distribution(args.observation_dist) as observation_url,
              sync_playwright() as playwright):
            browser = playwright.chromium.launch(
                **chromium_options(playwright.chromium, args.browser_executable, visible=args.visible),
            )
            try:
                results = run_cases(browser, url, observation_url, output, args.output, args.rust_failure)
            finally:
                browser.close()
    encoded = json.dumps(results, indent=2)
    if args.output:
        args.output.write_text(encoded, encoding="utf-8")
    print(encoded)


def run_cases(browser, url, observation_url, output, report, rust_failure):
    controls = output / "game-controls"
    results = {
        "browser": browser.version,
        "cases": [
            check_startup(browser, url, False, output / "startup"),
            check_startup(browser, url, True, output / "delayed-startup"),
        ],
        "game_controls": check_game_controls(browser, observation_url, controls),
        "production_progress": check_production_progress(
            browser, url, output / "production-progress", controls / "game-controls.rom",
        ),
        "nested_preferences": check_nested_preferences(browser, url, output / "nested-preferences"),
        "flat_preferences": check_flat_preferences(browser, url, output / "flat-preferences"),
        "unread_video": check_unread_video(browser, observation_url, output / "unread-video"),
        "latest_video_after_window_resumes": check_latest_video_after_window_resumes(
            browser, url, output / "latest-video",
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
    return results


if __name__ == "__main__":
    main()

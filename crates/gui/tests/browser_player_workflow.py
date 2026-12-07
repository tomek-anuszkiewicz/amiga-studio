"""Exercise Manual setup, local quick saves and disk swaps in Chromium.

Build the observation distribution with python tests/e2e/browser_support.py build, then
provide local ROM/ADF files and an installed Chromium executable.
File selection exercises the HTML input fallback and the picker adapter.
The write-back regression supplies real external file handles through that
adapter and checks Chromium's permissions and the operating system file.

The media case records the paused owner state and generated inputs in the
output's media directory.
"""
import argparse
from base64 import b64decode, b64encode
from copy import deepcopy
from functools import partial, reduce
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
from operator import xor
from struct import iter_unpack, pack
import sys
from tempfile import TemporaryDirectory
from urllib.parse import urlparse
from zipfile import ZIP_DEFLATED, ZipFile

from playwright.sync_api import sync_playwright

from browser_test_server import serve_distribution

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tests/e2e"))
from browser_support import (
    OBSERVATION_DIST, VIEWPORT_DEVICE_SCALE_FACTOR, chromium_options,
    fixed_viewport_launch_options, observed_context, require_distribution,
)


# eframe renders these controls into one canvas without individual browser
# accessibility nodes. Use visible control targets in the one-to-one canvas at 100% zoom.
VIEWPORT = {"width": 1280, "height": 800}
APPLICATION_TITLE = "Amiga 500 Player"
CONTROL_POINTS = {
    "Setup Kickstart": (106, 108),
    "Setup first Kickstart": (106, 158),
    # The first ROM's recognition and support labels wrap above this option.
    "Setup replacement Kickstart": (130, 227),
    "Configuration Kickstart": (106, 330),
    "Configuration first Kickstart": (106, 381),
    "Add Kickstart": (399, 12),
    "Manage Kickstarts": (506, 12),
    "Delete Kickstart": (540, 417),
    "Confirm deletion": (480, 430),
    "Manage Kickstarts Done": (513, 412),
    "Setup tab": (48, 12),
    "Select disk": (204, 131),
    "Start": (30, 223),
    "Quick save": (1107, 331),
    "Quick load": (1191, 331),
    "Game Manual setup": (47, 17),
    "Game Help": (111, 17),
    "Game Close Help": (793, 47),
    "Configurations Help": (610, 12),
    "Configurations Close Help": (1012, 37),
    "Configurations": (161, 12),
    "Configuration Name": (148, 149),
    "Configuration Cancel": (86, 788),
    "Pause / Resume binding": (122, 610),
    "Amiga port 2 device": (58, 484),
    "Amiga port 2 Disconnected": (62, 512),
    "Configuration Save": (29, 788),
    "Return to session": (278, 12),
    "DF0 dropdown": (1154, 79),
    "DF0 Eject / Empty": (1154, 105),
    "DF0 first disk": (1154, 128),
    "DF0 second disk": (1154, 151),
    "DF0 Read only": (1154, 102),
    "DF1 dropdown": (1154, 130),
    "DF1 second disk": (1154, 204),
    "Reset": (1093, 307),
}
# Visible text and its pixel mask in the fixed viewport at 100% zoom.
WRITE_PROTECTION_REASONS = {
    "denied": (
        "The browser has not granted write permission for this ADF.",
        839,
        "ae2532c3b55ce018b9df4b33a33f6ecead0346945fb06b384538e77613938f8f",
    ),
    "byte-only": (
        "This disk has no writable ADF file.",
        987,
        "d6e38d9280597b28c627365cd5dc763b8b51f3d9b95ee62582cb3c31b3062260",
    ),
}


def disk_reference(snapshot):
    return snapshot["state"]["floppy"]["drives"][0]["track_data"]


def decode_base64(value):
    assert isinstance(value, str)
    decoded = b64decode(value, validate=True)
    assert b64encode(decoded).decode("ascii") == value, "Non-canonical Base64"
    return decoded


def check_standard_encoding(page, snapshot):
    """Check that the captured machine and preview decode independently."""
    assert "version" not in snapshot["header"]
    assert snapshot["header"]["timestamp"] > 0
    read_only = snapshot["header"]["read_only"]
    assert len(read_only) == 4 and all(type(value) is bool for value in read_only)
    memory = snapshot["state"]["physical_memory"]
    assert len(decode_base64(memory["chip_ram"])) == 512 * 1024
    assert len(decode_base64(memory["slow_ram"])) == 512 * 1024
    assert memory["fast_ram"] is None
    frame = snapshot["state"]["denise"]["frame_builder"]["buffer"]
    assert len(decode_base64(frame)) == 720 * 568 * 4
    preview = snapshot["header"]["screenshot_png"]
    assert decode_base64(preview).startswith(b"\x89PNG\r\n\x1a\n")
    result = page.evaluate("""async ({preview, frame}) => {
        const decode = data => Uint8Array.from(atob(data), char => char.charCodeAt(0));
        const bitmap = await createImageBitmap(new Blob([decode(preview)], {type: "image/png"}));
        const {width, height} = bitmap;
        if (width !== 720 || height !== 568) return {width, height};
        const canvas = new OffscreenCanvas(width, height);
        const context = canvas.getContext("2d");
        context.drawImage(bitmap, 0, 0);
        bitmap.close();
        const rgba = context.getImageData(0, 0, width, height).data;
        const words = new DataView(decode(frame).buffer);
        for (let offset = 0; offset < rgba.length; offset += 4) {
            const word = words.getUint32(offset, true);
            if (rgba[offset] !== ((word >>> 16) & 255) ||
                rgba[offset + 1] !== ((word >>> 8) & 255) ||
                rgba[offset + 2] !== (word & 255) ||
                rgba[offset + 3] !== 255 || (word >>> 24) !== 255) {
                return {width, height, firstDifferentPixel: offset / 4};
            }
        }
        return {width, height};
    }""", {"preview": preview, "frame": frame})
    assert result == {"width": 720, "height": 568}, result


def check_source(snapshot, rom, disk, mounted_id=None, *, df1_connected=False):
    current_id = snapshot["header"]["association"]["mounted"][0]
    assert isinstance(current_id, str) and current_id
    if mounted_id is not None:
        assert current_id == mounted_id
    assert snapshot["header"]["association"] == {
        "game_id": None, "mounted": [current_id, None, None, None],
    }
    rom_reference = snapshot["state"]["physical_memory"]["kickstart_rom"]
    assert rom_reference == {
        "sha256": sha256(rom.read_bytes()).hexdigest(), "name": rom.name, "synthetic": False,
    }
    drives = snapshot["state"]["floppy"]["drives"]
    assert len(drives) == 4
    assert drives[0]["connected"] and drives[0]["disk_inserted"]
    assert disk_reference(snapshot) == {"locator": disk.name}
    for index, drive in enumerate(drives[1:], 1):
        assert drive["connected"] == (index == 1 and df1_connected)
        assert not drive["disk_inserted"] and drive["track_data"] is None
    return current_id


def check_empty_drive(snapshot):
    assert snapshot["header"]["association"]["mounted"] == [None] * 4
    drive = snapshot["state"]["floppy"]["drives"][0]
    assert drive["connected"] and not drive["disk_inserted"]
    assert disk_reference(snapshot) is None


def check_restored_state(actual, expected):
    assert actual["header"]["read_only"] == expected["header"]["read_only"]
    assert actual["state"]["cck"] == expected["state"]["cck"], "Load changed the paused CCK"
    assert actual["state"]["cpu"] == expected["state"]["cpu"], "Load changed the paused CPU"
    assert actual["state"] == expected["state"], "Load changed the paused machine"
    assert actual["header"]["screenshot_png"] == expected["header"]["screenshot_png"]


def check_quick_restore_boundary(page, saved, generation, output, *, protected=None):
    observed = observe_owner(page, quick_restore=True)
    restored = observed["snapshot"]
    output.write_text(json.dumps(restored), encoding="utf-8")
    assert observed["generation"] == generation
    assert observed["cck"] == saved["state"]["cck"]
    assert observed["running"] and observed["has_quicksave"]
    assert restored["header"]["read_only"] == saved["header"]["read_only"]
    assert restored["header"]["association"] == saved["header"]["association"]
    assert restored["state"]["cpu"] == saved["state"]["cpu"]
    expected_state = deepcopy(saved["state"])
    if protected is not None:
        expected_state["floppy"]["drives"][0]["write_protected"] = protected
    # Resuming discards queued speaker samples before the first CCK. The
    # sample storage, synthesis state and disk transfer state stay as saved.
    output_queue = expected_state["paula"]["audio"]["output"]
    output_queue["read_pos"] = output_queue["write_pos"]
    output_queue["sample_count"] = 0
    restored_state = restored["state"]
    if restored_state != expected_state:
        changed = expected_state.keys() ^ restored_state.keys()
        changed.update(key for key in expected_state.keys() & restored_state.keys()
                       if expected_state[key] != restored_state[key])
        raise AssertionError(f"Quick Load changed the saved machine components: {sorted(changed)}")
    assert restored["header"]["screenshot_png"] == saved["header"]["screenshot_png"]
    return restored


def player_context(browser):
    context = browser.new_context(
        viewport=VIEWPORT, device_scale_factor=VIEWPORT_DEVICE_SCALE_FACTOR, accept_downloads=True,
    )
    observe_player_context(context)
    return context


def observe_player_context(context):
    def observe_input(route):
        response = route.fetch()
        source = response.text()
        marker = "export function set_host_input_enabled(mouse, gamepads, interval_ms, generation) {"
        assert source.count(marker) == 1
        observation = """
    globalThis.observedGeneration = Number(generation);
    globalThis.observedInput = {mouse, gamepads};"""
        route.fulfill(response=response, body=source.replace(marker, marker + observation))

    context.route("**/host_bridge.js", observe_input)
    context.add_init_script("""
        window.showOpenFilePicker = undefined;
        const OriginalWorker = Worker;
        let machineWorker;
        let observationId = 0;
        window.observeMachineOwner = quickRestore => new Promise((resolve, reject) => {
            const id = ++observationId;
            const receive = ({data}) => {
                if (data.type !== 'owner-observation' || data.id !== id) return;
                window.clearTimeout(timeout);
                machineWorker.removeEventListener('message', receive);
                if (data.error) reject(new Error(data.error));
                else resolve(data.value);
            };
            const timeout = window.setTimeout(() => {
                machineWorker.removeEventListener('message', receive);
                reject(new Error('Missing reply from the Chromium verification owner'));
            }, 10000);
            machineWorker.addEventListener('message', receive);
            machineWorker.postMessage({type: 'observe-owner', id, quickRestore});
        });
        window.workerReport = {outputs:0, wakes:0, failures:[]};
        window.Worker = class extends OriginalWorker {
            constructor(url, options) {
                super(url, options);
                if (new URL(url, location.href).pathname.endsWith('/machine_worker.js')) {
                    machineWorker = this;
                }
                this.addEventListener('message', event => {
                    if (event.data.type === 'output') workerReport.outputs++;
                    if (event.data.type === 'failed') workerReport.failures.push(event.data.message);
                });
            }
            postMessage(message, ...args) {
                if (message === null) workerReport.wakes++;
                super.postMessage(message, ...args);
            }
        };
        Object.defineProperty(navigator.clipboard, "writeText", {
            value: async text => { globalThis.copiedText = text; }
        });
    """)


def click(page, control):
    x, y = CONTROL_POINTS[control] if isinstance(control, str) else control
    # Let the canvas consume hover and the pressed state on separate frames.
    page.mouse.move(x, y)
    page.wait_for_timeout(120)
    page.mouse.click(x, y, delay=80)
    page.wait_for_timeout(100)


def select_file(page, control, path):
    with page.expect_file_chooser() as chooser:
        click(page, control)
    if control == "Add Kickstart":
        entry = chooser.value.element
        assert entry.get_attribute("accept") == ".rom,.bin"
        assert not chooser.value.is_multiple()
    chooser.value.set_files(path)
    if control == "Add Kickstart":
        assert not page.locator('input[type="file"]').count()


def check_kickstart_picker(page, output):
    page.evaluate("""() => {
        window.showOpenFilePicker = options => {
            window.kickstartPicker = {
                options,
                active: navigator.userActivation.isActive,
            };
            return Promise.reject(new DOMException("Canceled", "AbortError"));
        };
    }""")
    click(page, "Add Kickstart")
    assert page.evaluate("window.kickstartPicker") == {
        "active": True,
        "options": {
            "id": "amiga-add-kickstart",
            "multiple": False,
            "types": [{"description": "Add Kickstart",
                       "accept": {"application/octet-stream": [".rom", ".bin"]}}],
        },
    }
    assert page.evaluate("observedGeneration") == 1

    page.evaluate("""() => {
        window.showOpenFilePicker = () => {
            const error = new DOMException("Picker read denied", "NotAllowedError");
            error.stack = "";
            return Promise.reject(error);
        };
    }""")
    click(page, "Add Kickstart")
    read_file_error(page, "Picker read denied", output / "kickstart-picker-error.png")

    page.evaluate("""() => {
        window.showOpenFilePicker = () => Promise.resolve([{
            getFile: async () => new File(["ROM"], "picked.rom"),
        }]);
    }""")
    click(page, "Add Kickstart")
    read_file_error(page, "expected 262144 bytes (256 KiB), got 3 bytes",
                    output / "kickstart-picker-selection.png")
    assert page.evaluate("observedGeneration") == 1

    page.evaluate("""() => {
        window.showOpenFilePicker = undefined;
        const originalClick = HTMLInputElement.prototype.click;
        HTMLInputElement.prototype.click = function () {
            if (this.type !== "file") return originalClick.call(this);
            HTMLInputElement.prototype.click = originalClick;
            window.kickstartFallbackCanceled = true;
            this.dispatchEvent(new Event("cancel"));
        };
    }""")
    click(page, "Add Kickstart")
    assert page.evaluate("window.kickstartFallbackCanceled")
    assert not page.locator('input[type="file"]').count()


def supply_kickstart(page, path):
    click(page, "Configurations")
    select_file(page, "Add Kickstart", path)
    page.wait_for_timeout(400)
    click(page, "Setup tab")
    click(page, "Setup Kickstart")
    click(page, "Setup first Kickstart")


def observe_owner(page, *, quick_restore=False):
    observed = json.loads(page.evaluate("boundary => observeMachineOwner(boundary)", quick_restore))
    assert observed["snapshot"]["state"]["cck"] == observed["cck"]
    return observed


def capture_state(page, path):
    snapshot = observe_owner(page)["snapshot"]
    path.write_text(json.dumps(snapshot, separators=(",", ":")), encoding="utf-8")
    return snapshot


def wait_generation(page, generation):
    page.wait_for_function("generation => globalThis.observedGeneration === generation",
                           arg=generation, timeout=30000)


def wait_gameplay_input(page, enabled):
    page.wait_for_function("enabled => window.observedInput?.gamepads === enabled",
                           arg=enabled, timeout=30000)


def wait_for_gui_draw(page):
    page.evaluate("() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))")


def drive_label(page):
    # Sample the DF0 text, leaving out the activity indicator and hover.
    _, y = CONTROL_POINTS["DF0 dropdown"]
    page.mouse.move(1040, y)
    return page.screenshot(clip={"x": 1128, "y": y - 7, "width": 60, "height": 14})


def drive_label_mask(page, screenshot, *, require_foreground=True):
    # Busy controls render the same glyphs with lower contrast. Compare the
    # foreground pixels relative to the background of each screenshot.
    encoded = b64encode(screenshot).decode("ascii")
    mask = page.evaluate("""async encoded => {
        const bytes = Uint8Array.from(atob(encoded), char => char.charCodeAt(0));
        const bitmap = await createImageBitmap(new Blob([bytes], {type: "image/png"}));
        const {width, height} = bitmap;
        const canvas = new OffscreenCanvas(width, height);
        const context = canvas.getContext("2d");
        context.drawImage(bitmap, 0, 0);
        bitmap.close();
        const pixels = context.getImageData(0, 0, width, height).data;
        const brightness = offset => pixels[offset] + pixels[offset + 1] + pixels[offset + 2];
        const background = brightness(0);
        const contrasts = Array.from({length: width * height}, (_, index) =>
            Math.abs(brightness(index * 4) - background));
        const cutoff = Math.max(...contrasts) * 0.3;
        return contrasts.map(contrast => contrast > cutoff ? "1" : "0").join("");
    }""", encoded)
    if require_foreground:
        assert "1" in mask, "DF0 label has no visible foreground"
    return mask


def select_disk(page, option, description, *, previous_label=None):
    if previous_label is None:
        previous_label = drive_label(page)
    before_mask = drive_label_mask(page, previous_label)
    click(page, "DF0 dropdown")
    click(page, option)
    for _ in range(20):
        after = drive_label(page)
        after_mask = drive_label_mask(page, after, require_foreground=False)
        if "1" in after_mask and after_mask != before_mask:
            return after
        page.wait_for_timeout(100)
    raise AssertionError(f"DF0 did not confirm {description}")


def check_remount(page, snapshot, rom, disk, replacement, generation, output, *, df1_connected=False):
    mounted_id = check_source(snapshot, rom, disk, df1_connected=df1_connected)
    mounted_label = drive_label(page)
    replacement_label = select_disk(page, "DF0 first disk", "the replacement disk")
    replacement_state = capture_state(page, output / "replacement-disk.json")
    replacement_id = check_source(replacement_state, rom, replacement, df1_connected=df1_connected)
    assert replacement_id != mounted_id
    assert replacement_state["state"]["cck"] == snapshot["state"]["cck"]
    assert page.evaluate("observedGeneration") == generation

    empty_label = select_disk(page, "DF0 Eject / Empty", "ejection")
    assert len({mounted_label, replacement_label, empty_label}) == 3
    empty = capture_state(page, output / "ejected-disk.json")
    check_empty_drive(empty)
    assert empty["state"]["cck"] == snapshot["state"]["cck"]
    assert select_disk(page, "DF0 second disk", "reinsertion") == mounted_label
    assert page.evaluate("observedGeneration") == generation, "Disk swap replaced the machine"
    remounted = capture_state(page, output / "remounted.json")
    check_source(remounted, rom, disk, mounted_id, df1_connected=df1_connected)
    assert remounted["state"]["cck"] == snapshot["state"]["cck"]
    return {"cck": remounted["state"]["cck"], "generation": generation, "ejected": True,
            "replacement_drive_id": replacement_id, "remounted_drive_id": mounted_id}


def check_offline_help(context, page, view, generation, output, panel, *, points=CONTROL_POINTS, below=False):
    """Check the Close control and scrollable body on the offline canvas."""
    label = f"{view} Help"
    close_label = f"{view} Close Help"
    help_x, help_y = points[label]
    toggle = {"x": help_x - 8, "y": help_y - 8, "width": 16, "height": 16}
    close_x, close_y = points[close_label]
    close = {"x": close_x - 20, "y": close_y - 8, "width": 40, "height": 16}
    stem = f"{view.lower()}-help"
    context.set_offline(True)
    try:
        page.mouse.move(0, 0)
        closed = page.screenshot(clip=panel)
        closed_header = page.screenshot(clip=close)
        inactive_toggle = page.screenshot(clip=toggle)
        click(page, points[label])
        page.mouse.move(0, 0)
        page.wait_for_timeout(400)
        # Retain the heading and instructions for review against the Markdown.
        page.screenshot(path=str(output / f"{stem}-offline.png"))
        initial = page.screenshot(clip=panel)
        open_header = page.screenshot(clip=close)
        active_toggle = page.screenshot(clip=toggle)
        assert initial != closed, f"{view} Help did not open offline"
        assert open_header != closed_header, f"{view} Help has no Close control"
        assert active_toggle != inactive_toggle, f"{view} Help is not marked open"
        page.mouse.move(panel["x"] + 50, panel["y"] + 50)
        page.mouse.wheel(0, 460)
        page.wait_for_timeout(500)
        page.mouse.move(0, 0)
        assert page.screenshot(clip=panel) != initial, f"{view} Help did not scroll"
        assert page.screenshot(clip=close) == open_header, f"{view} Close moved with the guide"
        page.screenshot(path=str(output / f"{stem}-scrolled.png"))

        def close_guide():
            click(page, points[close_label])
            page.mouse.move(0, 0)
            page.wait_for_timeout(300)
            assert page.screenshot(clip=toggle) == inactive_toggle, f"{view} Help is still marked open"
            header_after_close = page.screenshot(clip=close)
            assert header_after_close != open_header, f"{view} Close is still visible"
            after_close = page.screenshot(clip=panel)
            if below:
                # The bottom guide takes space from the display and controls.
                # The reopened guide must still start at the same content below.
                assert after_close != initial, f"{view} guide content remained visible"
            else:
                assert after_close == closed, f"{view} Help did not close"
                assert header_after_close == closed_header, f"{view} content did not fill the Help header"

        close_guide()
        page.screenshot(path=str(output / f"{stem}-closed.png"))
        click(page, points[label])
        page.mouse.move(0, 0)
        page.wait_for_timeout(300)
        assert page.screenshot(clip=panel) == initial, f"{view} Help did not reopen at the beginning"
        assert page.screenshot(clip=close) == open_header, f"{view} Help reopened without Close"
        assert page.screenshot(clip=toggle) == active_toggle, f"{view} Help reopened without being marked open"
        close_guide()
        assert page.evaluate("observedGeneration") == generation
    finally:
        context.set_offline(False)


def check_player_controls(application):
    # Canvas controls have no individual DOM nodes. Check the actual served Wasm
    # for the labels, guides and identifiers associated with each supported host.
    for label in (
        "Quick save", "Quick load", "Add Kickstart",
        "Game View player guide", "Configurations guide",
    ):
        assert label.encode() in application, f"Player label missing from browser Wasm: {label}"
    for label in (
        "Step Frame", "Debug View", "Developer Studio guide", "Open developer view",
        "Switching view…", "Game Library guide", "amiga-game-screenshot-button",
        "amiga-game-cover-button", "Load Binary from File", "Load Binary into Memory",
        "Recent binaries", "Load ROM from File", "Replace current session?",
        "Replace session", "Keep current session",
        "Import state…", "Export state…", "Export the current machine to a snapshot file.",
        "State download requested.", "amiga-state.json",
    ):
        assert label.encode() not in application, f"Unsupported label found in browser Wasm: {label}"


def check_workflow(browser, url, rom, disk, output):
    context = player_context(browser)
    page = context.new_page()
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    press = partial(click, page)
    save = partial(capture_state, page)

    stage = "startup"
    try:
        with page.expect_response(
            lambda response: urlparse(response.url).path.endswith("/gui_bg.wasm")
        ) as wasm:
            page.goto(url)
        page.wait_for_function("globalThis.observedGeneration === 1", timeout=30000)
        assert page.title() == APPLICATION_TITLE
        page.wait_for_timeout(800)
        counts = []
        for _ in range(3):
            page.wait_for_timeout(1100)
            counts.append(page.evaluate("workerReport.outputs"))
        assert len(set(counts)) == 1, f"Paused notifications continued without input: {counts}"
        page.screenshot(path=str(output / "setup.png"))
        stage = "persist the initial configuration"
        # Save a known catalog before checking Cancel. Otherwise the first periodic
        # framework save can create the storage key during the Cancel check.
        initial_name = "Browser Player fixture"
        press("Configurations")
        press("Configuration Name")
        page.keyboard.press("Control+a")
        page.keyboard.type(initial_name)
        press("Configuration Save")
        page.wait_for_function("name => localStorage.getItem('player_configurations')?.includes(name)",
                               arg=initial_name, timeout=30000)
        assert page.evaluate("observedGeneration") == 1
        stage = "reject wrong-sized Kickstarts"
        press("Configurations")
        check_kickstart_picker(page, output)
        for size in (262143, 262145, 524288):
            select_file(page, "Add Kickstart", {
                "name": "invalid.rom",
                "mimeType": "application/octet-stream",
                "buffer": bytes(size),
            })
            read_file_error(page, f"expected 262144 bytes (256 KiB), got {size} bytes",
                            output / f"unsupported-kickstart-{size}.png")
            assert page.evaluate("observedGeneration") == 1
        press("Setup tab")
        stage = "ROM selection"
        supply_kickstart(page, rom)
        stage = "disk selection"
        original_disk = disk.read_bytes()
        disk_digest = sha256(original_disk).digest()
        with page.expect_file_chooser() as chooser:
            press("Select disk")
        replacement = disk.with_name("replacement.adf" if disk.name != "replacement.adf" else "other.adf")
        chooser.value.set_files({
            "name": replacement.name,
            "mimeType": "application/octet-stream",
            "buffer": bytes([original_disk[0] ^ 0xFF]) * (880 * 1024),
        })
        page.wait_for_timeout(400)
        select_file(page, "Select disk", disk)
        page.wait_for_timeout(400)
        page.screenshot(path=str(output / "ready.png"))
        stage = "manual start"
        page.evaluate("document.title = 'Before manual start'")
        press("Start")
        page.wait_for_function("globalThis.observedGeneration === 2", timeout=30000)
        page.wait_for_timeout(600)
        assert page.title() == APPLICATION_TITLE
        page.screenshot(path=str(output / "game.png"))
        stage = "browser toolbar eligibility"
        check_player_controls(wasm.value.body())
        stage = "paused owner capture"
        wait_gameplay_input(page, True)
        page.keyboard.press("F5")
        page.wait_for_function("""async () => {
            const owner = JSON.parse(await observeMachineOwner(false));
            return !owner.running && !owner.pause_pending &&
                owner.snapshot.state.denise.frame_cursor.field_finished;
        }""", polling=250, timeout=30000)
        saved_path = output / "paused-fixture.json"
        saved = save(saved_path)
        check_standard_encoding(page, saved)
        saved_id = check_source(saved, rom, disk)
        assert saved["state"]["cck"] > 0
        stage = "local quick save"
        page.keyboard.press("F9")
        wait_for_gui_draw(page)
        assert page.evaluate("observedGeneration") == 2, "Quick Load ran without a saved slot"
        check_restored_state(save(output / "no-manual-quicksave.json"), saved)
        press("Quick save")
        page.wait_for_function("() => observeMachineOwner(false).then(value => JSON.parse(value).has_quicksave)",
                               timeout=30000)
        assert page.evaluate("observedGeneration") == 2
        stage = "retired program inputs"
        unexpected_pickers = []

        def reject_program_picker(chooser):
            unexpected_pickers.append("file chooser")
            chooser.set_files({
                "name": "retired.bin",
                "mimeType": "application/octet-stream",
                "buffer": bytes([0x60, 0xFE]),
            })

        page.on("filechooser", reject_program_picker)
        try:
            page.keyboard.press("Control+o")
            page.evaluate('''() => {
                const transfer = new DataTransfer();
                transfer.items.add(new File([new Uint8Array([0x60, 0xfe])], "retired.bin"));
                document.querySelector("canvas").dispatchEvent(new DragEvent("drop", {
                    dataTransfer: transfer, bubbles: true, cancelable: true,
                }));
            }''')
            page.wait_for_timeout(400)
        finally:
            page.remove_listener("filechooser", reject_program_picker)
        assert not unexpected_pickers, "Retired program shortcut opened a picker"
        assert page.evaluate("observedGeneration") == 2
        after_retired_inputs = save(output / "after-retired-inputs.json")
        assert after_retired_inputs["state"] == saved["state"], "Retired program inputs changed the machine"
        stage = "offline Game help"
        check_offline_help(context, page, "Game", 2, output,
                           {"x": 768, "y": 70, "width": 280, "height": 475})
        after_help = save(output / "after-help.json")
        assert after_help["state"] == saved["state"], "Reading Help changed the paused machine"
        stage = "configuration Cancel"
        stored_before_edit = page.evaluate("localStorage.getItem('player_configurations')")
        assert initial_name in stored_before_edit
        press("Game Manual setup")  # The existing machine remains paused.
        page.wait_for_timeout(300)
        press("Configurations")
        page.wait_for_timeout(300)
        page.screenshot(path=str(output / "configuration.png"))
        stage = "offline Configurations help"
        check_offline_help(context, page, "Configurations", 2, output,
                           {"x": 988, "y": 59, "width": 275, "height": 390})
        stage = "configuration Cancel"
        press("Configuration Name")
        page.keyboard.press("Control+a")
        page.keyboard.type("Cancelled edit")
        press("Configuration Cancel")
        page.wait_for_timeout(400)
        assert page.evaluate("localStorage.getItem('player_configurations')") == stored_before_edit
        assert page.evaluate("observedGeneration") == 2, "Cancel changed the machine generation"
        stage = "record browser keyboard shortcut"
        press("Configurations")
        page.wait_for_timeout(300)
        page.screenshot(path=str(output / "shortcut-editor.png"))
        press("Pause / Resume binding")  # Initially F5.
        page.screenshot(path=str(output / "shortcut-recording.png"))
        page.keyboard.press("F7")
        page.wait_for_timeout(300)
        stage = "configuration Save and changed-port return"
        press("Amiga port 2 device")
        page.wait_for_timeout(200)
        page.screenshot(path=str(output / "port-options.png"))
        press("Amiga port 2 Disconnected")
        press("Configuration Kickstart")
        press("Configuration first Kickstart")
        press("Configuration Save")
        page.wait_for_function("globalThis.observedGeneration === 3", timeout=30000)
        page.wait_for_timeout(300)
        press("Return to session")
        page.wait_for_timeout(300)
        changed = save(output / "changed-ports.json")
        expected = deepcopy(saved)
        expected["state"]["game_ports"]["state"]["port2"] = "None"
        check_restored_state(changed, expected)
        stage = "load old progress with current controls"
        press("Quick load")
        wait_generation(page, 4)
        current = check_quick_restore_boundary(page, expected, 4, output / "current-controls-boundary.json")
        assert page.title() == APPLICATION_TITLE
        page.keyboard.press("F7")
        wait_gameplay_input(page, False)
        paused = save(output / "current-controls-load.json")
        assert paused["state"]["game_ports"]["state"]["port2"] == "None"
        page.screenshot(path=str(output / "current-controls-load.png"))
        stage = "remount the saved ADF"
        remount = check_remount(page, paused, rom, disk, replacement, 4, output)
        assert remount["remounted_drive_id"] == saved_id
        assert sha256(disk.read_bytes()).digest() == disk_digest, "The original ADF changed"
        stage = "dispatch rebound browser shortcut"
        stored = page.evaluate("localStorage.getItem('player_configurations')")
        assert stored and 'pause:"F7"' in stored, "Recorded key was not published"
        paused = save(output / "before-rebound-shortcut.json")
        updates = page.evaluate("workerReport.outputs")
        page.keyboard.press("F7")
        page.wait_for_function("updates => workerReport.outputs > updates + 3", arg=updates)
        page.keyboard.press("F7")
        page.wait_for_timeout(300)
        advanced = save(output / "after-rebound-shortcut.json")
        assert advanced["state"]["cck"] > paused["state"]["cck"]
        page.wait_for_timeout(300)
        stopped = page.evaluate("workerReport.outputs")
        page.wait_for_timeout(500)
        assert page.evaluate("workerReport.outputs") == stopped, "F7 did not pause"

        stage = "Manual quick actions restore the saved disk or empty drive"
        check_source(advanced, rom, disk, saved_id)
        saved_label = drive_label(page)
        press("Quick save")
        replacement_label = select_disk(page, "DF0 first disk", "replacement before quick load")
        assert replacement_label != saved_label
        generation = page.evaluate("observedGeneration")
        updates = page.evaluate("workerReport.outputs")
        page.keyboard.press("F9")
        wait_generation(page, generation + 1)
        check_quick_restore_boundary(page, advanced, generation + 1, output / "quick-button-boundary.json")
        page.wait_for_function("updates => workerReport.outputs > updates + 3", arg=updates)
        page.keyboard.press("F7")
        page.wait_for_timeout(300)
        restored_quick = save(output / "quick-button-save.json")
        check_source(restored_quick, rom, disk, saved_id)
        assert drive_label(page) == saved_label
        assert restored_quick["state"]["cck"] > advanced["state"]["cck"]
        assert page.evaluate("observedGeneration") == generation + 1

        empty_label = select_disk(page, "DF0 Eject / Empty", "ejection before F6")
        empty_saved = save(output / "quick-empty-before-save.json")
        check_empty_drive(empty_saved)
        page.keyboard.press("F6")
        assert select_disk(page, "DF0 first disk", "insertion after saving empty") == replacement_label
        generation = page.evaluate("observedGeneration")
        updates = page.evaluate("workerReport.outputs")
        press("Quick load")
        wait_generation(page, generation + 1)
        check_quick_restore_boundary(page, empty_saved, generation + 1, output / "quick-empty-boundary.json")
        page.wait_for_function("updates => workerReport.outputs > updates + 3", arg=updates)
        page.keyboard.press("F7")
        page.wait_for_timeout(300)
        restored_quick = save(output / "quick-shortcut-save.json")
        check_empty_drive(restored_quick)
        assert drive_label(page) == empty_label
        assert restored_quick["state"]["cck"] > empty_saved["state"]["cck"]
        assert page.evaluate("observedGeneration") == generation + 1

        stage = "configuration persistence"
        assert rom.name in stored, "Selected configuration was not persisted before reopening"
        page.reload()
        page.wait_for_function("globalThis.observedGeneration === 1", timeout=30000)
        page.wait_for_timeout(500)
        page.screenshot(path=str(output / "reopened.png"))
        assert not observe_owner(page)["has_quicksave"], "A fresh page retained the previous quicksave"
        assert page.evaluate("localStorage.getItem('player_configurations')") == stored
        press("Start")
        assert page.evaluate("observedGeneration") == 1, "Stored Kickstart selection started without file bytes"
        assert not errors, errors
        assert not page.evaluate("workerReport.failures")
        return {"browser": browser.version, "paused_notifications": counts,
                "saved_cck": saved["state"]["cck"], "restored_cck": current["state"]["cck"],
                "current_ports": current["state"]["game_ports"]["state"]["port2"],
                "configuration_cancel": True, "stopped_configuration_save": True,
                "retired_program_inputs_ignored": True,
                "recorded_keyboard_shortcut": True,
                "shared_quicksave_buttons_and_shortcuts": True,
                "disk_remount": remount,
                "manual_setup_and_restore_title": APPLICATION_TITLE,
                "offline_help": ["Game", "Configurations"],
                "native_screenshot_action_excluded": True,
                "native_cover_action_excluded": True,
                "stored_kickstart_required_resupply": True, "errors": errors}
    except Exception:
        page.screenshot(path=str(output / "failure.png"))
        print(f"Failed browser workflow stage: {stage}")
        print(json.dumps({"errors": errors, "worker": page.evaluate("workerReport")}, indent=2))
        raise
    finally:
        context.close()


def create_media_fixtures(directory):
    rom = disk_recording_rom()
    replacement_rom = bytearray(256 * 1024)
    replacement_rom[:8] = pack(">II", 0x7F000, 0xFC0100)
    replacement_rom[0x100:0x104] = bytes.fromhex("7053 60fe")
    files = {"test.rom": rom, "replacement.rom": replacement_rom,
             "first.adf": bytes([0x31]) * (880 * 1024),
             "second.adf": bytes([0xA6]) * (880 * 1024)}
    for name, contents in files.items():
        path = directory / name
        if path.exists():
            assert path.read_bytes() == contents, f"Fixture contents differ at {path}"
        else:
            path.write_bytes(contents)
    return tuple(directory / name for name in files)


def start_page(context, url, errors):
    page = context.new_page()
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto(url)
    wait_generation(page, 1)
    # Check the premise of all fixed control targets before using them.
    canvas = page.locator("#amiga_canvas")
    geometry = canvas.evaluate("""canvas => {
        const rect = canvas.getBoundingClientRect();
        return [rect.x, rect.y, rect.width, rect.height, canvas.width, canvas.height, devicePixelRatio];
    }""")
    width, height = VIEWPORT["width"], VIEWPORT["height"]
    expected = [0, 0, width, height, width, height, VIEWPORT_DEVICE_SCALE_FACTOR]
    assert geometry == expected, f"Browser fixture needs a one-to-one canvas: {geometry}"
    page.wait_for_timeout(500)
    return page


def setup_files(page, rom, disks):
    supply_kickstart(page, rom)
    for disk in disks:
        select_file(page, "Select disk", disk)
        page.wait_for_timeout(400)


def read_file_error(page, expected_text, screenshot):
    # The error window is rendered into the canvas. Locate its red error label in
    # the centered window, then read the same selectable text the player sees.
    clip = {"x": 360, "y": 350, "width": 560, "height": 110}
    bounds = None
    for _ in range(40):
        encoded = b64encode(page.screenshot(clip=clip)).decode("ascii")
        bounds = page.evaluate("""async encoded => {
            const bytes = Uint8Array.from(atob(encoded), char => char.charCodeAt(0));
            const bitmap = await createImageBitmap(new Blob([bytes], {type: "image/png"}));
            const {width, height} = bitmap;
            const canvas = new OffscreenCanvas(width, height);
            const context = canvas.getContext("2d");
            context.drawImage(bitmap, 0, 0);
            bitmap.close();
            const pixels = context.getImageData(0, 0, width, height).data;
            let left = width, top = height, bottom = 0;
            for (let y = 0; y < height; y++) {
                for (let x = 0; x < width; x++) {
                    const i = (y * width + x) * 4;
                    const [red, green, blue] = pixels.subarray(i, i + 3);
                    if (red >= 125 && red > 2 * green && red > 2 * blue) {
                        left = Math.min(left, x);
                        top = Math.min(top, y);
                        bottom = Math.max(bottom, y);
                    }
                }
            }
            return left === width ? null : {left, top, bottom};
        }""", encoded)
        if bounds:
            break
        page.wait_for_timeout(100)
    page.screenshot(path=str(screenshot))
    assert bounds, f"No visible error matching {expected_text!r}"
    x = clip["x"] + bounds["left"]
    y = clip["y"] + bounds["top"]
    page.evaluate("globalThis.copiedText = ''")
    page.mouse.click(x + 12, y + 4, click_count=3)
    page.wait_for_timeout(120)
    page.keyboard.press("Control+c")
    page.wait_for_function("globalThis.copiedText.length > 0", timeout=5000)
    text = page.evaluate("globalThis.copiedText")
    assert expected_text in " ".join(text.split()), text
    # Close sits immediately below the displayed error label.
    page.mouse.click(x + 18, clip["y"] + bounds["bottom"] + 14, delay=80)
    page.wait_for_timeout(250)
    return text


def check_media_restore(browser, url, output):
    output.mkdir(parents=True, exist_ok=True)
    rom, replacement_rom, first, second = create_media_fixtures(output)
    original_digests = {
        path: sha256(path.read_bytes()).digest() for path in (rom, replacement_rom, first, second)
    }
    saved_path = output / "paused-fixture.json"
    context = player_context(browser)
    errors = []
    page = start_page(context, url, errors)
    try:
        # Save the normal profile, then open a fresh page with the same profile
        # configured for a second drive. Its tray starts empty.
        click(page, "Configurations")
        click(page, "Configuration Save")
        settings = page.wait_for_function(
            "localStorage.getItem('player_configurations')", timeout=30000,
        ).json_value()
        original_drives = "drives:(true,false,false,false)"
        assert settings.count(original_drives) == 1
        settings = settings.replace(original_drives, "drives:(true,true,false,false)")
        page.close()
        context.add_init_script(f"localStorage.setItem('player_configurations', {json.dumps(settings)});")
        page = start_page(context, url, errors)
        setup_files(page, rom, (first, second))
        click(page, "Start")
        wait_generation(page, 2)
        saved = checked_guest_read(page, saved_path, second.read_bytes()[:512])
        check_standard_encoding(page, saved)
        saved_id = check_source(saved, rom, second, df1_connected=True)
        assert saved["state"]["cck"] > 0
        assert saved["state"]["cpu"]["d"][0] == 0x2A
        frame = decode_base64(saved["state"]["denise"]["frame_builder"]["buffer"])
        assert pack("<I", 0xFF1199EE) in frame
        check_restored_state(capture_state(page, output / "browser-still-paused.json"), saved)

        saved_label = drive_label(page)
        click(page, "Quick save")
        select_disk(page, "DF0 first disk", "the replacement ADF")
        page.keyboard.press("F5")
        swapped = checked_guest_read(page, output / "manual-byte-only-swapped.json", first.read_bytes()[:512])
        swapped_id = check_source(swapped, rom, first, df1_connected=True)
        assert swapped_id != saved_id
        click(page, "DF1 dropdown")
        click(page, "DF1 second disk")
        before_load = capture_state(page, output / "manual-before-quick-load.json")
        assert before_load["header"]["association"]["mounted"] == [swapped_id, saved_id, None, None]
        assert before_load["state"]["floppy"]["drives"][1]["disk_inserted"]
        assert before_load["state"]["floppy"]["drives"][1]["track_data"] == {"locator": second.name}
        page.keyboard.press("F9")
        generation = 3
        wait_generation(page, generation)
        restored = check_quick_restore_boundary(page, saved, generation, output / "manual-byte-only-boundary.json")
        check_source(restored, rom, second, saved_id, df1_connected=True)
        loaded = checked_guest_read(
            page, output / "manual-byte-only-restored.json", second.read_bytes()[:512],
            after_reads=guest_completed_reads(saved),
        )
        check_source(loaded, rom, second, saved_id, df1_connected=True)
        assert loaded["state"]["floppy"]["drives"][0]["write_protected"]
        assert loaded["header"]["read_only"] == [True] * 4
        assert loaded["state"]["cck"] > saved["state"]["cck"]
        assert drive_label(page) == saved_label
        assert page.evaluate("observedGeneration") == generation
        remount = check_remount(page, loaded, rom, second, first, generation, output, df1_connected=True)
        assert remount["replacement_drive_id"] == swapped_id

        click(page, "Game Manual setup")
        click(page, "Configurations")
        select_file(page, "Add Kickstart", replacement_rom)
        page.wait_for_timeout(400)
        click(page, "Setup tab")
        click(page, "Setup Kickstart")
        click(page, "Setup replacement Kickstart")
        select_file(page, "Select disk", first)
        page.wait_for_timeout(400)
        assert page.evaluate("observedGeneration") == generation
        click(page, "Start")
        generation += 1
        wait_generation(page, generation)
        updates = page.evaluate("workerReport.outputs")
        page.wait_for_function("updates => workerReport.outputs > updates + 3",
                               arg=updates, timeout=30000)
        page.keyboard.press("F5")
        page.wait_for_timeout(400)
        replacement = capture_state(page, output / "browser-manual-replacement.json")
        assert page.evaluate("observedGeneration") == generation
        assert replacement["state"]["cck"] > 0
        assert replacement["state"]["cpu"]["d"][0] == 0x53
        check_source(replacement, replacement_rom, first, df1_connected=True)
        page.keyboard.press("F9")
        page.wait_for_timeout(300)
        assert page.evaluate("observedGeneration") == generation, "A new launch retained its previous quicksave"
        after_quick_load = capture_state(page, output / "browser-new-launch-no-quicksave.json")
        check_restored_state(after_quick_load, replacement)
        assert after_quick_load["header"]["association"] == replacement["header"]["association"]
        assert not observe_owner(page)["has_quicksave"]
        page.close()
        page = start_page(context, url, errors)
        assert not observe_owner(page)["has_quicksave"], "A fresh page retained the previous quicksave"
        click(page, "Start")
        assert page.evaluate("observedGeneration") == 1, "A fresh page started without its own media"
        assert not errors and not page.evaluate("workerReport.failures"), errors
    except Exception:
        page.screenshot(path=str(output / "paused-capture-failure.png"))
        raise
    finally:
        context.close()

    for path, digest in original_digests.items():
        assert sha256(path.read_bytes()).digest() == digest, f"Media changed at {path}"
    return {"saved_cck": saved["state"]["cck"], "restored_drive_id": saved_id,
            "replacement_drive_id": swapped_id, "saved_df1_empty": True, "disk_remount": remount,
            "manual_replacement_generation": generation}


def check_kickstart_removal(page, snapshot, rom, generation, output):
    click(page, "Game Manual setup")
    click(page, "Configurations")
    click(page, "Manage Kickstarts")
    page.screenshot(path=str(output / "browser-kickstart-catalog.png"))
    click(page, "Delete Kickstart")
    page.screenshot(path=str(output / "browser-kickstart-delete.png"))
    click(page, "Confirm deletion")
    click(page, "Manage Kickstarts Done")
    click(page, "Setup tab")
    click(page, "Start")
    assert page.evaluate("observedGeneration") == generation, "Removal changed the current machine"
    click(page, "Return to session")
    after = capture_state(page, output / "kickstart-removed.json")
    check_restored_state(after, snapshot)
    assert after["header"]["association"] == snapshot["header"]["association"]
    assert sha256(rom.read_bytes()).hexdigest() == after["state"]["physical_memory"]["kickstart_rom"]["sha256"]


def check_archive_imports(browser, url, output):
    """Boot three source formats and compare the first guest DMA sector."""
    expected = bytes([0x33]) * (880 * 1024)
    rom = output / "archive-reader.rom"
    rom.write_bytes(disk_recording_rom())
    zipped = BytesIO()
    with ZipFile(zipped, "w", compression=ZIP_DEFLATED) as archive:
        archive.writestr("disks/Archive Fill.adf", expected)
        archive.writestr("readme.txt", "Ignore this member")
    seven_z = Path(__file__).parent / "fixtures/disk-import/single-disk.7z"
    results = {}
    for filename, contents in (
        ("Archive Fill.adf", expected),
        ("Browser ZIP.zip", zipped.getvalue()),
        ("Browser 7z.7z", seven_z.read_bytes()),
    ):
        context = player_context(browser)
        errors = []
        page = start_page(context, url, errors)
        try:
            supply_kickstart(page, rom)
            with page.expect_file_chooser() as chooser:
                click(page, "Select disk")
            assert chooser.value.is_multiple()
            assert chooser.value.element.get_attribute("accept") == ".adf,.zip,.7z"
            chooser.value.set_files({
                "name": filename,
                "mimeType": "application/octet-stream",
                "buffer": contents,
            })
            page.wait_for_timeout(400)
            click(page, "Start")
            wait_generation(page, 2)
            snapshot = checked_guest_read(page, output / (filename + ".json"), expected[:512])
            check_source(snapshot, rom, Path("Archive Fill.adf"))
            assert snapshot["state"]["cck"] > 0
            results[filename] = sha256(guest_dma_sector(snapshot)).hexdigest()
            if filename == "Archive Fill.adf":
                check_kickstart_removal(page, snapshot, rom, 2, output)
            assert not errors, errors
            assert not page.evaluate("workerReport.failures")
        except Exception:
            page.screenshot(path=str(output / (filename + "-failure.png")))
            raise
        finally:
            context.close()
    assert len(set(results.values())) == 1, results
    return results


def encode_sector_zero(payload):
    """Encode an AmigaDOS sector with an independently computed checksum."""
    mask = 0x55555555

    def halves(value):
        return (value >> 1) & mask, value & mask

    header = [*halves(0xFF00000B), *([0] * 8)]
    odd, even = zip(*(halves(value) for (value,) in iter_unpack(">I", payload)))
    data = odd + even
    words = [*header, *halves(reduce(xor, header)), *halves(reduce(xor, data)), *data]
    result = bytearray(bytes.fromhex("aaaa aaaa 4489 4489"))
    previous = 1
    for value in words:
        for byte in pack(">I", value):
            clocks = ~(byte << 1 | byte >> 1 | previous << 7) & 0xAA
            result.append(byte | clocks)
            previous = byte & 1
    assert len(result) == 1088
    return result


def disk_recording_rom(payload=None, *, guard_recording_edges=False):
    """Loop over reads, or attempt one write regardless of protection and read back."""
    rom = bytearray(256 * 1024)
    rom[:8] = pack(">II", 0x7F000, 0xFC0100)
    program = BytesIO()

    def immediate(opcode, value, address):
        program.write(pack(">HHI", opcode, value, address))

    def custom(register, value):
        immediate(0x33FC, value, 0xDFF000 + register)  # MOVE.W #value,absolute.L

    def wait_bit(address, bit, branch):
        program.write(pack(">HHIH", 0x0839, bit, address, branch | 0xF6))

    def wait_dma():
        # MOVE.W INTREQR,D2; BTST #1,D2; BEQ.S back to MOVE.
        program.write(bytes.fromhex("3439 00df f01e 0802 0001 67f4"))

    def wait_index():
        wait_bit(0xBFDD00, 4, 0x6700)  # CIA-B ICR FLAG, looping until set.

    def arm(length):
        custom(0x024, length)
        custom(0x024, length)

    program.write(bytes.fromhex("46fc 2700"))  # Mask interrupts while polling.
    if payload is None:
        custom(0x180, 0x019E)
    immediate(0x13FC, 0xFE, 0xBFE001)  # CIA-A PA0 low, releasing the ROM overlay.
    immediate(0x13FC, 0x01, 0xBFE201)  # PA0 output, sense lines stay inputs.
    immediate(0x13FC, 0xFF, 0xBFD100)
    immediate(0x13FC, 0xFF, 0xBFD300)  # CIA-B drive controls as outputs.
    immediate(0x13FC, 0x7F, 0xBFD100)  # Enable motor before selecting DF0.
    immediate(0x13FC, 0x77, 0xBFD100)  # DF0, lower head, no step.
    if payload is not None:
        raw = encode_sector_zero(payload)
        if guard_recording_edges:
            # Keep written transitions away from the pulses outside the gate.
            # The raw ADF projects both onto the same bit grid.
            guard = bytes(2)
            raw = guard + raw + guard
        for index, (word,) in enumerate(iter_unpack(">H", raw)):
            immediate(0x33FC, word, 0x2000 + index * 2)
    wait_bit(0xBFE001, 5, 0x6600)  # READY is active low.
    if payload is not None:
        program.write(bytes.fromhex("7019"))  # D0 shows the guest is waiting for fire.
        wait_bit(0xBFE001, 7, 0x6600)  # Default port 2 joystick fire, active low.
        program.write(bytes.fromhex("7037"))  # D0 shows the recording has started.
    program.write(bytes.fromhex("7200 1239 00bf e001"))  # Record CIA-A PA in D1.
    custom(0x024, 0)
    custom(0x020, 0)
    custom(0x022, 0x2000)
    custom(0x07E, 0x4489)
    custom(0x09E, 0x8500)  # Set FAST and WORDSYNC.
    custom(0x096, 0x8210)  # Enable disk DMA and its master.
    wait_index()  # Clear a latched INDEX from motor spin-up.
    if payload is not None:
        wait_index()  # Start writing at the next track boundary.
        arm(0xC000 | len(raw) // 2)
        wait_dma()
        wait_index()  # DSKBLK can precede the end of the write FIFO.
    read_sector = program.tell()
    custom(0x09C, 0x1002)
    custom(0x024, 0)
    custom(0x022, 0x5000)
    wait_index()
    # The sector needs up to 541 words after sync. Paula can omit the last
    # requested word, so request one spare.
    arm(0x8000 | (541 + 1))
    wait_dma()
    if payload is None:
        program.write(bytes.fromhex("5283"))  # Count completed reads in D3.
    program.write(bytes.fromhex("702a"))  # Signal completion in D0.
    if payload is None:
        program.write(pack(">Bb", 0x60, read_sector - (program.tell() + 2)))
    else:
        program.write(bytes.fromhex("60fe"))
    program = program.getvalue()
    rom[0x100:0x100 + len(program)] = program
    return rom


def pause_when_guest(page, output, condition, failure):
    for _ in range(8):
        page.wait_for_timeout(1250)
        page.keyboard.press("F5")
        page.wait_for_timeout(250)
        state = capture_state(page, output)
        if condition(state):
            return state
        page.keyboard.press("F5")
    raise AssertionError(failure)


def checked_guest_recording(page, output, expected, read_only, *, protected=None):
    state = pause_when_guest(
        page, output, lambda snapshot: snapshot["state"]["cpu"]["d"][0] == 0x2A,
        "Guest did not finish the disk write and read DMA",
    )
    assert state["header"]["read_only"] == [read_only, True, True, True]
    if protected is None:
        protected = read_only
    assert state["state"]["floppy"]["drives"][0]["write_protected"] == protected
    sense = state["state"]["cpu"]["d"][1]
    assert bool(sense & 8) == (not protected), f"Unexpected CIA-A PA3 value: {sense:#04x}"
    assert guest_dma_sector(state) == expected, "Guest DMA read a sector other than the expected one"
    return state


def guest_dma_sector(state):
    ram = decode_base64(state["state"]["physical_memory"]["chip_ram"])
    readback = ram[0x5000:0x5000 + 1082]
    # Paula can synchronize on either of the two consecutive sync words.
    offset = 58 if readback.startswith(bytes.fromhex("4489")) else 56
    odd = iter_unpack(">I", readback[offset:offset + 512])
    even = iter_unpack(">I", readback[offset + 512:offset + 1024])
    mask = 0x55555555
    return b"".join(pack(">I", ((o & mask) << 1) | (e & mask))
                    for (o,), (e,) in zip(odd, even))


def guest_completed_reads(snapshot):
    return snapshot["state"]["cpu"]["d"][3]


def checked_guest_read(page, output, expected, *, after_reads=0):
    return pause_when_guest(
        page, output, lambda state: (
            state["state"]["cpu"]["d"][0] == 0x2A
            and guest_completed_reads(state) > after_reads
            and guest_dma_sector(state) == expected
        ), "Guest DMA did not read the current disk's expected sector",
    )


def pause_at_guest_write_trigger(page, output):
    return pause_when_guest(
        page, output, lambda state: state["state"]["cpu"]["d"][0] == 0x19,
        "Guest did not reach the joystick trigger for recording",
    )


def resume_guest_for_recording(page):
    updates = page.evaluate("workerReport.outputs")
    page.keyboard.press("F5")
    page.wait_for_function("updates => workerReport.outputs > updates + 3", arg=updates)
    page.keyboard.press("z", delay=500)  # Default port 2 joystick fire.


def supply_local_disk_handle(context, page, path, permission):
    # CDP passes a real external file to Chromium. Replace the OS picker for one
    # selection so the application receives the handle through its normal picker adapter.
    page.evaluate("""() => {
        window.testAdfHandle = null;
        window.testAdfRequest = null;
        window.addEventListener('dragover', event => event.preventDefault(), {capture: true});
        window.addEventListener('drop', event => {
            event.preventDefault();
            event.stopImmediatePropagation();
            event.dataTransfer.items[0].getAsFileSystemHandle().then(handle => {
                window.testAdfHandle = handle;
            });
        }, {capture: true, once: true});
    }""")
    cdp = context.new_cdp_session(page)
    args = {"x": 40, "y": 390, "data": {
        "items": [], "files": [str(path.resolve())], "dragOperationsMask": 1,
    }}
    try:
        for event in ("dragEnter", "dragOver", "drop"):
            cdp.send("Input.dispatchDragEvent", {"type": event, **args})
        page.wait_for_function("window.testAdfHandle instanceof FileSystemFileHandle")
    finally:
        cdp.detach()
    page.evaluate("""() => {
        const handle = window.testAdfHandle;
        const request = handle.requestPermission.bind(handle);
        handle.requestPermission = async descriptor => {
            const active = navigator.userActivation.isActive;
            const result = await request(descriptor);
            window.testAdfRequest = {mode: descriptor.mode, result, active};
            return result;
        };
        const originalPicker = window.showOpenFilePicker;
        window.showOpenFilePicker = () => {
            window.showOpenFilePicker = originalPicker;
            return Promise.resolve([handle]);
        };
    }""")
    click(page, "Select disk")
    page.wait_for_function("Boolean(window.testAdfRequest)")
    assert page.evaluate("window.testAdfRequest") == {
        "mode": "readwrite", "result": permission, "active": True,
    }
    page.wait_for_timeout(300)


def persistent_player_context(chromium, executable, profile, write_guard, *, launch_options=None, visible=False):
    preferences = Path(profile) / "Default" / "Preferences"
    preferences.parent.mkdir()
    preferences.write_text(json.dumps({
        "profile": {"default_content_setting_values": {"file_system_write_guard": write_guard}},
    }), encoding="utf-8")
    options = (chromium_options(chromium, executable, visible=visible) if launch_options is None else
               fixed_viewport_launch_options(launch_options))
    context = chromium.launch_persistent_context(
        profile, viewport=VIEWPORT, device_scale_factor=VIEWPORT_DEVICE_SCALE_FACTOR,
        accept_downloads=True, **options,
    )
    observe_player_context(context)
    return context


def raw_recording_image(sector):
    # At PAL FAST write speed one turn contains about 101,340 bits. Place
    # sector zero at index and fill the gap with alternating clock pulses.
    bits = 101340
    allocation = (bits + 15) // 16 * 2
    descriptor = pack(">HHII", 0, 1, allocation, bits)
    track = bytes(encode_sector_zero(sector)).ljust(allocation, b"\xaa")
    other_track = b"\x92\x49" * (allocation // 2)
    return b"UAE-1ADF" + pack(">HH", 0, 160) + descriptor * 160 + track + other_track * 159


def check_write_protection_tooltip(page, permission, screenshot):
    reason, left, expected_mask = WRITE_PROTECTION_REASONS[permission]
    # Include the left edge of the popup so a longer message with the same
    # ending changes the mask. The standing DF0 explanation is below this crop.
    clip = {"x": left, "y": 123, "width": 1194 - left, "height": 19}

    def visible_mask():
        encoded = b64encode(page.screenshot(clip=clip)).decode("ascii")
        mask = page.evaluate("""async encoded => {
            const bytes = Uint8Array.from(atob(encoded), char => char.charCodeAt(0));
            const bitmap = await createImageBitmap(new Blob([bytes], {type: "image/png"}));
            const {width, height} = bitmap;
            const context = new OffscreenCanvas(width, height).getContext("2d");
            context.drawImage(bitmap, 0, 0);
            bitmap.close();
            const pixels = context.getImageData(0, 0, width, height).data;
            return Array.from({length: width * height}, (_, index) => {
                const offset = index * 4;
                return Math.max(pixels[offset], pixels[offset + 1], pixels[offset + 2]) < 175 ? 1 : 0;
            });
        }""", encoded)
        return sha256(bytes(mask)).hexdigest()

    x, y = CONTROL_POINTS["DF0 Read only"]
    page.mouse.move(1040, y)
    assert visible_mask() != expected_mask, f"DF0 tooltip appeared without hovering: {reason}"
    page.mouse.move(x, y)
    for _ in range(20):
        actual_mask = visible_mask()
        if actual_mask == expected_mask:
            break
        page.wait_for_timeout(100)
    page.screenshot(path=str(screenshot))
    assert actual_mask == expected_mask, f"Hovering DF0 Read only did not show: {reason}"


def check_restored_write_protection_reason(page, permission):
    reason, _, _ = WRITE_PROTECTION_REASONS[permission]
    # Select the wrapped DF0 explanation below the quick actions.
    page.evaluate("globalThis.copiedText = ''")
    page.mouse.move(1103, 352)
    page.mouse.down()
    wait_for_gui_draw(page)
    page.mouse.move(1268, 383, steps=12)
    page.mouse.up()
    wait_for_gui_draw(page)
    page.keyboard.press("Control+c")
    page.wait_for_function("globalThis.copiedText.length > 0", timeout=5000)
    text = page.evaluate("globalThis.copiedText")
    assert " ".join(text.split()) == reason, text


def check_browser_disk_write_back(chromium, executable, url, output, *, visible=False):
    output.mkdir(parents=True, exist_ok=True)
    source_sector = bytes(range(256)) * 2
    changed_sector = bytes(511) + b"\xf1"
    original = source_sector + b"\x93" * (901120 - 512)
    expected = changed_sector + original[512:]
    rom = output / "recording.rom"
    rom.write_bytes(disk_recording_rom(changed_sector))
    result = {}
    for permission, chrome_setting in (("granted", 1), ("denied", 2), ("byte-only", 2), ("extended", 1)):
        extended = permission == "extended"
        if extended:
            original = raw_recording_image(source_sector)
            rom = output / "extended-recording.rom"
            rom.write_bytes(disk_recording_rom(changed_sector, guard_recording_edges=True))
        case = output / permission
        case.mkdir(exist_ok=True)
        disk = case / "recording.adf"
        disk.write_bytes(original)
        with TemporaryDirectory(prefix="chrome-", dir=case) as profile:
            context = persistent_player_context(chromium, executable, profile, chrome_setting, visible=visible)
            with observed_context(context, case, "write-back-failure.png"):
                errors = []
                page = start_page(context, url, errors)
                supply_kickstart(page, rom)
                if permission == "byte-only":
                    select_file(page, "Select disk", disk)
                else:
                    supply_local_disk_handle(context, page, disk, "granted" if extended else permission)
                    if permission == "granted":
                        observe_selected_disk_handle(page)
                click(page, "Start")
                wait_generation(page, 2)
                before_protected = pause_at_guest_write_trigger(page, case / "before-protected-recording.json")
                if permission in ("denied", "byte-only"):
                    page.keyboard.press("F6")
                resume_guest_for_recording(page)
                protected = checked_guest_recording(page, case / "protected.json", source_sector, True)
                disk_id = check_source(protected, rom, disk)
                assert disk.read_bytes() == original, "Protected recording changed the external file"

                if permission == "granted":
                    before_unlock = page.evaluate("testAdfIo.events.length")
                click(page, "DF0 Read only")
                if permission in ("granted", "extended"):
                    toggled = capture_state(page, case / "toggle.json")
                    assert toggled["header"]["read_only"] == [False, True, True, True]
                    assert not toggled["state"]["floppy"]["drives"][0]["write_protected"]
                    check_source(toggled, rom, disk, disk_id)
                    if permission == "granted":
                        reopened = page.evaluate("start => testAdfIo.events.slice(start)", before_unlock)
                        assert reopened == [["read", disk.name]], reopened
                        assert disk.read_bytes() == original
                    click(page, "Reset")
                    wait_generation(page, 3)
                    writable_request = pause_at_guest_write_trigger(page, case / "before-writable-recording.json")
                    assert writable_request["header"]["read_only"] == [False, True, True, True]
                    if permission == "granted":
                        page.evaluate("name => Object.assign(testAdfIo, {events: [], delayClose: name})", disk.name)
                    resume_guest_for_recording(page)
                    if permission == "granted":
                        check_pause_during_pending_write(page, case, rom, disk, disk_id, original, expected)
                        page.keyboard.press("F5")
                        wait_gameplay_input(page, True)
                    writable = checked_guest_recording(page, case / "writable.json", changed_sector, False)
                    if extended:
                        current = disk.read_bytes()
                        start = 12 + 160 * 12
                        end = start + (101340 + 15) // 16 * 2
                        assert current[:start] == original[:start]
                        assert current[start:end] != original[start:end]
                        assert current[end:] == original[end:]
                        expected = current
                    assert disk.read_bytes() == expected, "External ADF differs before eject"
                    check_source(writable, rom, disk, disk_id)
                    select_disk(page, "DF0 Eject / Empty", "ejection after write-back")
                    select_disk(page, "DF0 first disk", "reopening the written file")
                    click(page, "Reset")
                    wait_generation(page, 4)
                    pause_at_guest_write_trigger(page, case / "before-reopened-recording.json")
                    resume_guest_for_recording(page)
                    reopened = checked_guest_recording(page, case / "reopened.json", changed_sector, True)
                    check_source(reopened, rom, disk, disk_id)
                    assert disk.read_bytes() == expected
                else:
                    check_write_protection_tooltip(page, permission, case / "write-protection-reason.png")
                    toggled = capture_state(page, case / "toggle.json")
                    check_restored_state(toggled, protected)
                    assert toggled["header"]["read_only"] == [True] * 4
                    assert disk.read_bytes() == original
                    click(page, "Quick load")
                    wait_generation(page, 3)
                    restored = check_quick_restore_boundary(
                        page, before_protected, 3, case / "protected-restore-boundary.json",
                    )
                    check_source(restored, rom, disk, disk_id)
                    assert restored["header"]["read_only"] == [True] * 4
                    assert restored["state"]["floppy"]["drives"][0]["write_protected"]
                    pause_at_guest_write_trigger(page, case / "before-restored-recording.json")
                    check_restored_write_protection_reason(page, permission)
                    assert disk.read_bytes() == original
                    resume_guest_for_recording(page)
                    attempted = checked_guest_recording(
                        page, case / "attempted-recording.json", source_sector, True,
                    )
                    check_source(attempted, rom, disk, disk_id)
                    assert page.evaluate("observedGeneration") == 3
                    assert disk.read_bytes() == original, "Protected guest write changed the external file"
                assert not errors and not page.evaluate("workerReport.failures"), errors
                result[permission] = sha256(disk.read_bytes()).hexdigest()
    assert result["granted"] != result["denied"] == result["byte-only"]
    return result


def observe_selected_disk_handle(page):
    """Let the test delay an operation on a real handle without substituting its bytes."""
    page.evaluate("""() => {
        const handle = window.testAdfHandle;
        const name = handle.name;
        const io = window.testAdfIo ??= {events: []};
        const getFile = handle.getFile.bind(handle);
        handle.getFile = async () => {
            io.events.push(['read', name]);
            if (io.delayRead === name) await new Promise(resolve => { io.openFile = resolve; });
            return getFile();
        };
        const queryPermission = handle.queryPermission.bind(handle);
        handle.queryPermission = async descriptor => {
            // Simulate a grant revoked after capture; all file I/O still uses this handle.
            if (descriptor.mode === 'readwrite' && io.denyWrite === name) return 'denied';
            return queryPermission(descriptor);
        };
        const createWritable = handle.createWritable.bind(handle);
        handle.createWritable = async options => {
            (io.writerModes ??= []).push(options?.mode ?? null);
            const stream = await createWritable(options);
            const close = stream.close.bind(stream);
            stream.close = async () => {
                io.events.push(['closing', name]);
                if (io.delayClose === name) await new Promise(resolve => { io.closeFile = resolve; });
                await close();
                io.events.push(['committed', name]);
            };
            return stream;
        };
    }""")


def check_pause_during_pending_write(page, output, rom, disk, disk_id, original, expected):
    page.wait_for_function("typeof testAdfIo.closeFile === 'function'", timeout=30000)
    pending = [["read", disk.name], ["closing", disk.name]]
    assert page.evaluate("testAdfIo.events") == pending
    before_pause = observe_owner(page)
    assert before_pause["running"] and not before_pause["pause_pending"]

    page.keyboard.press("F5")
    wait_gameplay_input(page, False)
    for _ in range(10):
        during_pause = observe_owner(page)
        if during_pause["pause_pending"]:
            break
        page.wait_for_timeout(100)
    else:
        raise AssertionError("Owner did not acknowledge the pending Pause")
    assert during_pause["running"]
    assert during_pause["cck"] == before_pause["cck"], "Clock advanced during the held file write"
    assert during_pause["generation"] == before_pause["generation"] == 3
    held = during_pause["snapshot"]
    assert page.evaluate("observedGeneration") == 3
    assert page.evaluate("testAdfIo.events") == pending
    assert disk.read_bytes() == original, "The delayed file replaced the original before close"
    check_source(held, rom, disk, disk_id)
    assert held["header"]["read_only"] == [False, True, True, True]
    assert not held["state"]["floppy"]["drives"][0]["write_protected"]

    page.evaluate("testAdfIo.closeFile()")
    committed = pending + [["committed", disk.name]]
    page.wait_for_function("expected => JSON.stringify(testAdfIo.events) === JSON.stringify(expected)",
                           arg=committed, timeout=30000)
    # The owner can now finish the video field and acknowledge Pause.
    for _ in range(4):
        paused = capture_state(page, output / "paused-after-committed-write.json")
        if paused["state"]["denise"]["frame_cursor"]["field_finished"]:
            break
        page.wait_for_timeout(200)
    else:
        raise AssertionError("Game did not pause at a completed field after the write acknowledgement")
    assert paused["state"]["cck"] >= held["state"]["cck"]
    still_paused = capture_state(page, output / "game-after-committed-write.json")
    check_restored_state(still_paused, paused)
    check_source(still_paused, rom, disk, disk_id)
    assert still_paused["header"]["read_only"] == [False, True, True, True]
    assert not still_paused["state"]["floppy"]["drives"][0]["write_protected"]
    assert page.evaluate("observedGeneration") == 3
    assert page.evaluate("testAdfIo.events") == committed
    assert disk.read_bytes() == expected, "Chromium committed unexpected ADF bytes"


def check_manual_restore_with_handles(chromium, executable, url, output, *, visible=False):
    output.mkdir(parents=True, exist_ok=True)
    saved_disk = output / "saved-a.adf"
    live_disk = output / "live-b.adf"
    rom = output / "manual-restore.rom"
    recording = bytes(range(256)) * 2
    edited_sector = bytes([0x7B]) * 512
    saved_bytes = bytes([0x19]) * 901120
    live_bytes = bytes([0xD6]) * 901120
    expected_saved = edited_sector + saved_bytes[512:]
    expected_live = recording + live_bytes[512:]
    saved_disk.write_bytes(saved_bytes)
    live_disk.write_bytes(live_bytes)
    rom.write_bytes(disk_recording_rom(recording))

    with TemporaryDirectory(prefix="chrome-", dir=output) as profile:
        context = persistent_player_context(chromium, executable, profile, 1, visible=visible)
        with observed_context(context, output, "manual-restore-failure.png"):
            errors = []
            page = start_page(context, url, errors)
            supply_kickstart(page, rom)
            supply_local_disk_handle(context, page, live_disk, "granted")
            observe_selected_disk_handle(page)
            # Keep a same-name copy available alongside the real selection.
            select_file(page, "Select disk", {
                "name": saved_disk.name, "mimeType": "application/octet-stream", "buffer": saved_bytes,
            })
            page.wait_for_timeout(400)
            supply_local_disk_handle(context, page, saved_disk, "granted")
            observe_selected_disk_handle(page)
            click(page, "Start")
            wait_generation(page, 2)
            pause_at_guest_write_trigger(page, output / "before-unlock.json")
            click(page, "DF0 Read only")
            saved = capture_state(page, output / "saved-slot.json")
            saved_id = check_source(saved, rom, saved_disk)
            assert saved["header"]["read_only"] == [False, True, True, True]
            assert not saved["state"]["floppy"]["drives"][0]["write_protected"]
            saved_label = drive_label(page)
            click(page, "Quick save")
            after_save = capture_state(page, output / "game-after-quick-save.json")
            check_restored_state(after_save, saved)
            check_source(after_save, rom, saved_disk, saved_id)
            assert page.evaluate("observedGeneration") == 2
            live_label = select_disk(page, "DF0 first disk", "the live disk B", previous_label=saved_label)
            assert live_label != saved_label
            live_label_mask = drive_label_mask(page, live_label)
            assert live_label_mask != drive_label_mask(page, saved_label)
            live = capture_state(page, output / "live-before-failed-restore.json")
            live_id = check_source(live, rom, live_disk)
            assert live_id != saved_id
            assert live["header"]["read_only"] == [True] * 4

            # A previously working handle becomes unreadable. Neither its stale
            # selection bytes nor the available same-name copy can take its place.
            missing = saved_disk.with_suffix(".moved")
            saved_disk.rename(missing)
            page.evaluate("testAdfIo.events.length = 0")
            try:
                page.keyboard.press("F9")
                error = read_file_error(page, "is unavailable", output / "missing-handle-file.png")
                assert "DF0" in error and saved_disk.name in error
                assert page.evaluate("testAdfIo.events") == [["read", saved_disk.name]]
                assert page.evaluate("observedGeneration") == 2
                assert drive_label(page) == live_label
                after_failure = capture_state(page, output / "live-after-failed-restore.json")
                check_restored_state(after_failure, live)
                check_source(after_failure, rom, live_disk, live_id)
                assert live_disk.read_bytes() == live_bytes
                assert missing.read_bytes() == saved_bytes
            finally:
                missing.rename(saved_disk)

            with saved_disk.open("r+b") as file:
                file.write(edited_sector)
            click(page, "DF0 Read only")
            unlocked = capture_state(page, output / "live-before-recording.json")
            assert unlocked["header"]["read_only"] == [False, True, True, True]
            assert not unlocked["state"]["floppy"]["drives"][0]["write_protected"]
            page.evaluate("""({saved, live}) => Object.assign(testAdfIo, {
                events: [], delayClose: live, delayRead: saved, denyWrite: saved,
            })""", {"saved": saved_disk.name, "live": live_disk.name})
            resume_guest_for_recording(page)
            page.wait_for_function("typeof testAdfIo.closeFile === 'function'", timeout=30000)

            # The live recording has reached Chromium's writable stream. Quick
            # Load must wait for its close, then wait for A's current file read.
            pending_write = [["read", live_disk.name], ["closing", live_disk.name]]
            assert page.evaluate("testAdfIo.events") == pending_write
            wakes = page.evaluate("workerReport.wakes")
            click(page, "Quick load")
            page.wait_for_function("wakes => workerReport.wakes > wakes", arg=wakes)
            assert page.evaluate("observedGeneration") == 2
            assert drive_label_mask(page, drive_label(page)) == live_label_mask
            assert page.evaluate("testAdfIo.events") == pending_write
            assert live_disk.read_bytes() == live_bytes
            assert saved_disk.read_bytes() == expected_saved

            page.evaluate("testAdfIo.closeFile()")
            page.wait_for_function("typeof testAdfIo.openFile === 'function'", timeout=30000)
            completed_io = pending_write + [["committed", live_disk.name], ["read", saved_disk.name]]
            assert page.evaluate("testAdfIo.events") == completed_io
            assert page.evaluate("observedGeneration") == 2
            assert drive_label_mask(page, drive_label(page)) == live_label_mask
            assert live_disk.read_bytes() == expected_live
            page.evaluate("testAdfIo.openFile()")
            wait_generation(page, 3)
            boundary = check_quick_restore_boundary(
                page, saved, 3, output / "handle-restore-boundary.json", protected=True,
            )
            check_source(boundary, rom, saved_disk, saved_id)

            restored = pause_at_guest_write_trigger(page, output / "restored-slot.json")
            check_source(restored, rom, saved_disk, saved_id)
            assert restored["state"]["cck"] > saved["state"]["cck"]
            assert restored["header"]["read_only"] == [False, True, True, True]
            assert restored["state"]["floppy"]["drives"][0]["write_protected"]
            assert drive_label(page) == saved_label
            check_restored_write_protection_reason(page, "denied")
            resume_guest_for_recording(page)
            readback = checked_guest_recording(
                page, output / "restored-guest-read.json", edited_sector, False, protected=True,
            )
            check_source(readback, rom, saved_disk, saved_id)
            assert page.evaluate("observedGeneration") == 3
            assert page.evaluate("testAdfIo.events") == completed_io
            assert saved_disk.read_bytes() == expected_saved, "Denied guest write changed disk A"
            assert live_disk.read_bytes() == expected_live, "Quick Load changed the committed disk B"
            assert not errors and not page.evaluate("workerReport.failures"), errors
            return {"generation": 3, "unreadable_source": error, "file_operations": completed_io,
                    "saved_cck": after_save["state"]["cck"],
                    "guest_sector": sha256(guest_dma_sector(readback)).hexdigest()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--browser-executable", required=True)
    parser.add_argument("--rom", type=Path)
    parser.add_argument("--disk", type=Path)
    parser.add_argument("--dist", type=Path, default=OBSERVATION_DIST)
    parser.add_argument("--output", type=Path, default=Path(".agent/tmp/browser-player"))
    parser.add_argument("--write-back-only", action="store_true",
                           help="Run only the browser ADF write-back and handle restoration regressions")
    args = parser.parse_args()
    if not __debug__:
        parser.error("The browser player workflow requires Python assertions")
    if not args.write_back_only and (args.rom is None or args.disk is None):
        parser.error("--rom and --disk are required for the full workflow")
    require_distribution(args.dist)
    args.output.mkdir(parents=True, exist_ok=True)
    with serve_distribution(args.dist) as url, sync_playwright() as playwright:
        result = {}
        if not args.write_back_only:
            browser = playwright.chromium.launch(
                **chromium_options(playwright.chromium, args.browser_executable, visible=True),
            )
            try:
                result = check_workflow(browser, url, args.rom, args.disk, args.output)
                result["archive_guest_sector_digests"] = check_archive_imports(browser, url, args.output)
                result["media_restore"] = check_media_restore(browser, url, args.output / "media")
            finally:
                browser.close()
        result["disk_write_back"] = check_browser_disk_write_back(
            playwright.chromium, args.browser_executable, url, args.output / "write-back", visible=True,
        )
        result["manual_restore_with_handles"] = check_manual_restore_with_handles(
            playwright.chromium, args.browser_executable, url, args.output / "manual-restore", visible=True,
        )
        (args.output / "result.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()

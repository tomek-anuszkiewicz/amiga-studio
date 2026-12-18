"""Exercise the packaged browser Player, saved progress and durable disk images."""

import argparse
from base64 import b64decode, b64encode
from copy import deepcopy
from functools import reduce
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
from operator import xor
from struct import iter_unpack, pack
import sys
from time import monotonic, time
from tempfile import TemporaryDirectory, mkdtemp
from urllib.parse import urlparse

from PIL import Image
from playwright.sync_api import sync_playwright

import browser_extended_adf as extended_adf
from browser_test_server import serve_distribution

TESTS_ROOT = Path(__file__).resolve().parents[3] / "tests"
sys.path.insert(0, str(TESTS_ROOT / "e2e"))
sys.path.insert(0, str(TESTS_ROOT / "browser_demo"))
from browser_support import (
    VIEWPORT_DEVICE_SCALE_FACTOR, build_browser_distribution, chromium_options,
    fixed_viewport_launch_options, observed_context, write_library_fixture,
)


# eframe renders these controls into one canvas. These points select the visible
# controls for the fixed 1280 by 800, one-to-one diagnostic canvas.
VIEWPORT = {"width": 1280, "height": 800}
APPLICATION_TITLE = "Amiga 500 Player"
FIRST_GAME_GENERATION = 2
GAME_ID = "browser-player-fixture"
# Keep disk fixture titles short so Progress saved fits on the same toolbar row.
GAME_TITLE = "Disk saves"
CONTROL_POINTS = {
    "Game & saves": (54, 17),
    "Game Close Help": (793, 47),
    "Controls": (144, 12),
    "Session Help": (344, 12),
    "Session Close Help": (1013, 37),
    "Configuration Cancel": (86, 788),
    "Pause / Resume binding": (122, 610),
    "Configuration Save": (29, 788),
    "Return to session": (256, 12),
    "Library Reset": (32, 68),
    "DF0 dropdown": (1154, 79),
    "DF0 Eject / Empty": (1154, 105),
    "DF0 first disk": (1154, 128),
    "DF0 second disk": (1154, 151),
    "DF0 third disk": (1154, 174),
    "DF0 Read only": (1154, 102),
    "DF1 dropdown": (1154, 130),
    "DF1 Eject / Empty": (1154, 156),
    "DF1 first disk": (1154, 182),
    "DF1 second disk": (1154, 204),
    "Reset": (1093, 307),
    "Quick save": (1107, 331),
    "Quick load": (1177, 331),
    "Save progress": (1095, 358),
    "Game Resume": (1090, 285),
    "Game Fullscreen": (148, 17),
    "Storage Show": (120, 782),
    "Storage Hide": (120, 721),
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


def check_source(snapshot, rom, disk, mounted_id=None, *, df1_connected=False, game_id=GAME_ID):
    current_id = snapshot["header"]["association"]["mounted"][0]
    assert isinstance(current_id, str) and current_id
    if mounted_id is not None:
        assert current_id == mounted_id
    assert snapshot["header"]["association"] == {
        "game_id": game_id, "mounted": [current_id, None, None, None],
    }
    rom_reference = snapshot["state"]["physical_memory"]["kickstart_rom"]
    assert rom_reference["sha256"] == sha256(rom.read_bytes()).hexdigest()
    assert Path(rom_reference["name"]).name == rom.name
    assert rom_reference["synthetic"] is False
    drives = snapshot["state"]["floppy"]["drives"]
    assert len(drives) == 4
    assert drives[0]["connected"] and drives[0]["disk_inserted"]
    assert disk_reference(snapshot) == {"locator": current_id}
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


def check_quick_restore_boundary(page, saved, generation, output, *, protected=None, running=True):
    observed = observe_owner(page, quick_restore=True)
    restored = observed["snapshot"]
    output.write_text(json.dumps(restored), encoding="utf-8")
    assert observed["generation"] == generation
    assert observed["cck"] == saved["state"]["cck"]
    assert observed["running"] is running
    assert restored["header"]["read_only"] == saved["header"]["read_only"]
    assert restored["header"]["association"] == saved["header"]["association"]
    assert restored["state"]["cpu"] == saved["state"]["cpu"]
    expected_state = deepcopy(saved["state"])
    if protected is not None:
        expected_state["floppy"]["drives"][0]["write_protected"] = protected
    # Resuming discards queued speaker samples before the first CCK. The
    # sample storage, synthesis state and disk transfer state stay as saved.
    if running:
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


def observe_player_context(context, *, floppy_frame=False):
    def observe_bridge(route):
        response = route.fetch()
        source = response.text()
        marker = "export function set_host_input_enabled(mouse, gamepads, interval_ms, generation) {"
        assert source.count(marker) == 1
        observation = """
    globalThis.observedGeneration = Number(generation);
    globalThis.observedInput = {mouse, gamepads};"""
        route.fulfill(response=response, body=source.replace(marker, marker + observation))

    def observe_disk_storage(route):
        response = route.fetch()
        source = response.text()
        marker = "export async function read_host_adf(file, writable) {"
        assert source.count(marker) == 1
        # Capture the owner before the bridge looks up the requested package
        # disk. The ordinary adapter still resolves and reads that disk.
        observation = """
    if (globalThis.adfTransactions?.observeLookup === file) {
        adfTransactions.observeLookup = null;
        if (adfTransactions.observeIngress) {
            adfTransactions.lookupIngress = await takeAdfIngress();
        }
        adfTransactions.lookup = JSON.parse(await observeMachineOwner(false));
    }
"""
        if floppy_frame:
            # Startup must open both mounted disks before the guest can Run.
            # Arm once, before either disk read completes in the host adapter.
            observation += """
    globalThis.floppyFrameObservationStart ??= startFloppyFrameObservation();
    await globalThis.floppyFrameObservationStart;
"""
        source = source.replace(marker, marker + observation)
        marker = "export function write_host_track(file, revision, apply, valid) {"
        assert source.count(marker) == 1
        source = source.replace(marker, marker + """
    if (globalThis.adfTransactions && adfTransactions.firstWriteDrawsHeld === undefined)
        adfTransactions.firstWriteDrawsHeld = window.holdDiskDraws;""")
        marker = "    const send = data => receiver.postMessage(data);"
        assert source.count(marker) == 1
        source = source.replace(marker, """
    const send = data => {
        if (!globalThis.holdDiskResult?.(receiver, data)) receiver.postMessage(data);
    };""")
        marker = "            resolve(result);"
        assert source.count(marker) == 1
        source = source.replace(marker, """
            if (globalThis.adfTransactions?.holdFailure && !Array.isArray(result)) {
                adfTransactions.releaseFailure = () => resolve(result);
            } else resolve(result);""")
        route.fulfill(response=response, body=source)

    context.route("**/host_bridge.js", observe_bridge)
    context.route("**/disk_storage.js", observe_disk_storage)
    context.add_init_script("""
        const OriginalWorker = Worker;
        let machineWorker;
        let observationId = 0;
        const observeMachineWorker = (type, quickRestore) => new Promise((resolve, reject) => {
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
            machineWorker.postMessage({type, id, quickRestore});
        });
        window.observeMachineOwner = quickRestore => observeMachineWorker('observe-owner', quickRestore);
        window.observeMachineVideo = () => observeMachineWorker('observe-video').then(JSON.parse);
        window.observeDf0TrackZero = () => observeMachineWorker('observe-df0-track-zero').then(cells => Array.from(cells));
        window.observeGuestDiskRead = () => observeMachineWorker('observe-guest-disk-read').then(JSON.parse);
        const preparedImages = [];
        window.observeHostAdfPreparation = (request, generation, drive, disk, bytes) => {
            if (!(bytes instanceof Uint8Array)) throw new Error('Expected typed image bytes');
            let binary = '';
            for (let offset = 0; offset < bytes.length; offset += 32768) {
                binary += String.fromCharCode(...bytes.subarray(offset, offset + 32768));
            }
            preparedImages.push({phase: 'image', request, generation, drive, disk, bytes: btoa(binary)});
            if (preparedImages.length > 32) preparedImages.shift();
        };
        window.takeAdfIngress = async () => {
            const worker = await observeMachineWorker('observe-adf-ingress');
            const images = preparedImages.splice(0);
            const ordered = [];
            for (const event of worker) {
                if (event.phase === 'reply') {
                    const image = images.findIndex(entry => entry.request === event.request);
                    if (image >= 0) ordered.push(...images.splice(image, 1));
                }
                ordered.push(event);
            }
            return ordered.concat(images);
        };
        window.startRecordingGateObservation = () => observeMachineWorker('start-recording-gates');
        window.takeRecordingGates = () => observeMachineWorker('observe-recording-gates').then(JSON.parse);
        window.startFloppyFrameObservation = () => observeMachineWorker('start-floppy-frame');
        window.observeFloppyFrame = () => observeMachineWorker('observe-floppy-frame').then(JSON.parse);
        window.workerReport = {outputs: 0, wakes: 0, failures: [], startups: 0, adfMessages: []};
        function recordAdfMessage(direction, message) {
            if ((message?.type === 'adf' && message.operation === 'read') ||
                message?.type === 'adf-result') {
                workerReport.adfMessages.push({direction, type: message.type, operation: message.operation});
            }
        }
        window.Worker = class extends OriginalWorker {
            constructor(url, options) {
                super(url, options);
                if (new URL(url, location.href).pathname.endsWith('/machine_worker.js')) {
                    machineWorker = this;
                    workerReport.startups++;
                }
                this.addEventListener('message', event => {
                    if (this === machineWorker) recordAdfMessage('from worker', event.data);
                    if (event.data.type === 'output') workerReport.outputs++;
                    if (event.data.type === 'failed') workerReport.failures.push(event.data.message);
                });
            }
            postMessage(message, ...args) {
                if (this === machineWorker) recordAdfMessage('to worker', message);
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


def observe_owner(page, *, quick_restore=False):
    observed = json.loads(page.evaluate("boundary => observeMachineOwner(boundary)", quick_restore))
    assert observed["snapshot"]["state"]["cck"] == observed["cck"]
    return observed


def observe_video(page):
    return page.evaluate("observeMachineVideo()")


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


def check_offline_help(context, page, view, generation, output, panel, *, help_at, close_at):
    """Check the offline guide and leave it open to exercise screen navigation."""
    help_x, help_y = help_at
    toggle = {"x": help_x - 8, "y": help_y - 8, "width": 16, "height": 16}
    close_x, close_y = close_at
    close = {"x": close_x - 20, "y": close_y - 8, "width": 40, "height": 16}
    stem = f"{view}-help"
    context.set_offline(True)
    try:
        page.mouse.move(0, 0)
        closed = page.screenshot(clip=panel)
        closed_header = page.screenshot(clip=close)
        inactive_toggle = page.screenshot(clip=toggle)
        click(page, help_at)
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
            click(page, close_at)
            page.mouse.move(0, 0)
            page.wait_for_timeout(300)
            assert page.screenshot(clip=toggle) == inactive_toggle, f"{view} Help is still marked open"
            header_after_close = page.screenshot(clip=close)
            assert header_after_close != open_header, f"{view} Close is still visible"
            assert page.screenshot(clip=panel) == closed, f"{view} Help did not restore the layout"
            assert header_after_close == closed_header, f"{view} content did not fill the Help header"

        close_guide()
        page.screenshot(path=str(output / f"{stem}-closed.png"))
        click(page, help_at)
        page.mouse.move(0, 0)
        page.wait_for_timeout(300)
        assert page.screenshot(clip=panel) == initial, f"{view} Help did not reopen at the beginning"
        assert page.screenshot(clip=close) == open_header, f"{view} Help reopened without Close"
        assert page.screenshot(clip=toggle) == active_toggle, f"{view} Help reopened without being marked open"
        assert page.evaluate("observedGeneration") == generation
    finally:
        context.set_offline(False)


def check_player_controls(application):
    # Canvas controls have no individual DOM nodes. Check the actual served Wasm
    # for the labels, guides and identifiers associated with each supported host.
    for label in (
        "Quick save", "Quick load", "Game & saves", "Controls", "Open controls",
        "# Playing in your browser", "Click the Amiga display to capture the mouse.",
        "# Controls", "Choose and edit a joystick mapping",
        "# Game & saves", "Choose a prepared start or saved progress",
    ):
        assert label.encode() in application, f"Player label missing from browser Wasm: {label}"
    for label in (
        "Step Frame", "Debug View", "Developer Studio guide", "Open developer view",
        "Switching view\u2026", "Manual setup", "Add Kickstart", "amiga-game-screenshot-button",
        "amiga-game-cover-button", "Load Binary from File", "Load Binary into Memory",
        "Recent binaries", "Load ROM from File", "Replace current session?",
        "Replace session", "Keep current session",
        "Import state…", "Export state…", "Export the current machine to a snapshot file.",
        "State download requested.", "amiga-state.json",
        "# Playing on desktop", "In the native app, `Escape` goes to the Amiga",
        "# Configurations guide", "A profile stores hardware and control settings",
        "# Game Library guide", "The native app opens to the Game Library.",
        "Open Configurations",
    ):
        assert label.encode() not in application, f"Unsupported label found in browser Wasm: {label}"


def start_page(context, url, errors, *, generation=None):
    page = context.new_page()
    page.on("pageerror", lambda error: errors.append(error.stack or str(error)))
    page.goto(url)
    if generation is None:
        page.wait_for_function("typeof globalThis.observedGeneration === 'number'", timeout=30000)
    else:
        wait_generation(page, generation)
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


def error_label_bounds(page, clip):
    encoded = b64encode(page.screenshot(clip=clip)).decode("ascii")
    return page.evaluate("""async encoded => {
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


def read_file_error(page, expected_text, screenshot):
    # Locate the centered error label and read the same selectable canvas
    # text the player sees. One press of OK must clear the dialog.
    clip = {"x": 360, "y": 350, "width": 560, "height": 110}
    previous = None
    bounds = None
    for _ in range(40):
        drawn = error_label_bounds(page, clip)
        # A newly sized window can move between frames. Take the click point
        # from a settled label so the copy gesture stays away from OK.
        if drawn and previous and all(abs(drawn[edge] - previous[edge]) <= 1 for edge in drawn):
            bounds = drawn
            break
        previous = drawn
        page.wait_for_timeout(100)
    page.screenshot(path=str(screenshot))
    assert bounds, f"No visible error matching {expected_text!r}"
    x = clip["x"] + bounds["left"]
    y = clip["y"] + bounds["top"]
    text = copy_label(page, (x + 12, y + 4))
    assert expected_text in text, text
    # The ordinary dialog's OK button sits below the error label.
    click(page, (x + 12, clip["y"] + bounds["bottom"] + 14))
    wait_for_gui_draw(page)
    assert error_label_bounds(page, clip) is None, "One OK did not dismiss the error"
    return text


def copy_label(page, point):
    page.evaluate("globalThis.copiedText = ''")
    page.mouse.click(*point, click_count=3)
    page.wait_for_timeout(120)
    page.keyboard.press("Control+c")
    page.wait_for_function("globalThis.copiedText.length > 0", timeout=5000)
    return " ".join(page.evaluate("globalThis.copiedText").split())


def toolbar_message_mask(page, screenshot):
    # Isolate the default dark toolbar's cyan feedback text. The machine
    # status uses different colors, and its changing width shifts the label.
    points = page.evaluate("""async encoded => {
        const bytes = Uint8Array.from(atob(encoded), char => char.charCodeAt(0));
        const bitmap = await createImageBitmap(new Blob([bytes], {type: 'image/png'}));
        const {width, height} = bitmap;
        const context = new OffscreenCanvas(width, height).getContext('2d');
        context.drawImage(bitmap, 0, 0);
        bitmap.close();
        const pixels = context.getImageData(0, 0, width, height).data;
        const points = [];
        for (let i = 0; i < width * height; i++) {
            const red = pixels[4 * i], green = pixels[4 * i + 1], blue = pixels[4 * i + 2];
            if (green >= 120 && green > 1.6 * red && blue > green && blue - green <= 24) {
                points.push([i % width, Math.floor(i / width)]);
            }
        }
        return points;
    }""", b64encode(screenshot).decode("ascii"))
    if not points:
        return None, set()
    left = min(x for x, _ in points)
    top = min(y for _, y in points)
    return (left, top), {(x - left, y - top) for x, y in points}


def toolbar_screenshot(page):
    return page.screenshot(clip={"x": 0, "y": 0, "width": VIEWPORT["width"], "height": 28})


def wait_for_toolbar_message_to_clear(page):
    deadline = monotonic() + 15
    while monotonic() < deadline:
        page.mouse.move(2, 2)
        wait_for_gui_draw(page)
        if not toolbar_message_mask(page, toolbar_screenshot(page))[1]:
            return
        # A pointer move also repaints when Game is paused.
        page.mouse.move(3, 2)
    raise AssertionError("An earlier Game toolbar message did not expire")


def read_progress_saved(page, screenshot):
    deadline = monotonic() + 5
    while monotonic() < deadline:
        image = toolbar_screenshot(page)
        origin, mask = toolbar_message_mask(page, image)
        if origin is not None:
            screenshot.write_bytes(image)
            left, top = origin
            assert copy_label(page, (left + 12, top + 4)) == "Progress saved"
            return mask
        wait_for_gui_draw(page)
    raise AssertionError("The Game toolbar did not display Progress saved after the write committed")


def matches_toolbar_message(mask, expected):
    # Allow for differences in rasterization when the label moves with the
    # status text. Compare its visible glyphs at their new position.
    return len(mask & expected) > 0.75 * len(mask | expected)


def storage_panel_region(page):
    # This corner lies outside the guest picture at the fixture's fixed size.
    page.mouse.move(0, 0)
    return page.screenshot(clip={"x": 0, "y": 767, "width": 145, "height": 33})


def check_one_recording_report(page, screenshot):
    page.screenshot(path=str(screenshot))
    # A second report would move the start of this bottom panel up by a row
    # group. The header and all three lines must occupy the one-report layout.
    for point, expected in (
        ((25, 721), "Storage errors"),
        ((35, 745), "Publish disk recording"),
        ((152, 745), "DF0"),
        ((205, 745), "recording.adf"),
        ((45, 765), "The original disk mount is no longer authorized"),
        ((45, 785), "The update did not reach storage."),
    ):
        assert copy_label(page, point) == expected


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


def disk_recording_rom(payload=None, *, guard_recording_edges=False, second_payload=None):
    """Read sectors, or trigger a write and read back the bytes through guest DMA."""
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
        # Give the host time to withhold draws after the real input reached
        # the guest. The transaction observer checks that draws are still held.
        wait_index()
        wait_index()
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
        if second_payload is not None:
            # A protected first attempt stays at the readback marker. On a
            # writable disk the guest performs its second write by itself.
            program.write(bytes.fromhex("0801 0003 6602 60fe"))
            second_raw = encode_sector_zero(second_payload)
            if guard_recording_edges:
                second_raw = guard + second_raw + guard
            for index in range(0, len(raw), 2):
                if raw[index:index+2] != second_raw[index:index+2]:
                    immediate(0x33FC, int.from_bytes(second_raw[index:index+2], "big"), 0x2000 + index)
            custom(0x09C, 0x1002)
            custom(0x024, 0)
            custom(0x022, 0x2000)
            wait_index()
            wait_index()
            arm(0xC000 | len(second_raw) // 2)
            wait_dma()
            wait_index()
            program.write(bytes.fromhex("702b"))  # The second physical write has closed.
        program.write(bytes.fromhex("60fe"))
    program = program.getvalue()
    rom[0x100:0x100 + len(program)] = program
    return rom


# The guest uses PAL clocks, a 300 RPM spindle, and FAST disk DMA.
PAL_CCK_HZ = 3_546_895
DISK_TURN_CCK = PAL_CCK_HZ // 5
SPINDLE_READY_CCK = (PAL_CCK_HZ + 1) // 2
SECTOR_DMA_CCK = (542 * 16 * PAL_CCK_HZ + 499_999) // 500_000
PAL_FIELD_CCK = (PAL_CCK_HZ + 49) // 50
# The read loop allows an initial INDEX clear, the next INDEX, WORDSYNC
# alignment, and a fresh transfer if DMA was already armed during replacement.
DISK_READ_CCK = SPINDLE_READY_CCK + 4 * DISK_TURN_CCK + 2 * SECTOR_DMA_CCK + PAL_FIELD_CCK
# From fire the recording waits for four INDEX edges, for write closure, for
# the read INDEX, and then for WORDSYNC. Include both transfers and a field.
DISK_RECORDING_CCK = 7 * DISK_TURN_CCK + 2 * SECTOR_DMA_CCK + PAL_FIELD_CCK


def wait_for_video(page, predicate, failure, *, timeout=30):
    deadline = monotonic() + timeout
    while monotonic() < deadline:
        sample = observe_video(page)
        if predicate(sample):
            return sample
        page.wait_for_timeout(25)
    raise AssertionError(f"Host watchdog expired while {failure}")


def wait_for_disk_guest(page, output, start_cck, budget, observe_completion):
    deadline = monotonic() + 12
    sample = None
    outcome = "host watchdog"
    try:
        while monotonic() < deadline:
            sample = observe_video(page)
            if sample["cck"] - start_cck > budget:
                outcome = "guest CCK deadline"
                break
            terminal = observe_completion(sample)
            if terminal is not None:
                sample = terminal
                if sample["cck"] - start_cck <= budget:
                    outcome = "completed"
                    return sample
                outcome = "guest CCK deadline"
                break
            page.wait_for_timeout(25)
        raise AssertionError(f"Disk guest {output.stem}: {outcome}, start={start_cck}, last={sample}")
    finally:
        output.with_suffix(".timing.json").write_text(json.dumps({
            "outcome": outcome, "start_cck": start_cck, "budget_cck": budget,
            "terminal": sample,
        }), encoding="utf-8")


def checked_guest_recording(page, output, expected, read_only, *, start_cck, protected=None):
    wait_for_disk_guest(page, output, start_cck, DISK_RECORDING_CCK,
                        lambda sample: sample if sample["running"] and sample["d0"] == 0x2A else None)
    state = pause_game(page)["snapshot"]
    output.write_text(json.dumps(state), encoding="utf-8")
    assert state["state"]["cpu"]["d"][0] == 0x2A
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
    return decode_dma_sector(ram[0x5000:0x5000 + 1082])


def decode_dma_sector(readback):
    # Paula can synchronize on either of the two consecutive sync words.
    offset = 58 if readback.startswith(bytes.fromhex("4489")) else 56
    odd = iter_unpack(">I", readback[offset:offset + 512])
    even = iter_unpack(">I", readback[offset + 512:offset + 1024])
    mask = 0x55555555
    return b"".join(pack(">I", ((o & mask) << 1) | (e & mask))
                    for (o,), (e,) in zip(odd, even))


def guest_completed_reads(snapshot):
    return snapshot["state"]["cpu"]["d"][3]


def wait_for_fresh_sector(page, output, expected, *, start_cck, after_reads):
    def matching_read(sample):
        if not sample["running"] or sample["d0"] != 0x2A or sample["d3"] <= after_reads:
            return None
        read = page.evaluate("observeGuestDiskRead()")
        buffer = bytes(read.pop("buffer"))
        if (read["running"] and read["d0"] == 0x2A and read["d3"] > after_reads
                and decode_dma_sector(buffer) == expected):
            return read
        return None

    return wait_for_disk_guest(page, output, start_cck, DISK_READ_CCK, matching_read)


def checked_guest_read(page, output, expected, *, start_cck=0, after_reads=0):
    read = wait_for_fresh_sector(page, output, expected, start_cck=start_cck, after_reads=after_reads)
    state = pause_game(page)["snapshot"]
    assert state["state"]["cpu"]["d"][0] == 0x2A
    assert guest_completed_reads(state) >= read["d3"]
    assert guest_dma_sector(state) == expected, "The paused state did not retain the guest readback"
    output.write_text(json.dumps(state), encoding="utf-8")
    return state


def pause_at_guest_write_trigger(page, output):
    wait_for_video(page, lambda sample: sample["d0"] == 0x19, "waiting for the guest recording trigger",
                   timeout=12)
    state = pause_game(page)["snapshot"]
    assert state["state"]["cpu"]["d"][0] == 0x19
    output.write_text(json.dumps(state), encoding="utf-8")
    return state


def resume_guest_for_recording(page, *, hold_draws=False):
    updates = page.evaluate("workerReport.outputs")
    page.keyboard.press("F5")
    page.wait_for_function("updates => workerReport.outputs > updates + 3", arg=updates)
    start = observe_video(page)
    assert start["running"] and start["d0"] == 0x19
    if hold_draws:
        # The GUI forwards the DOM key during its update. Admit that input
        # before freezing draws, then let the guest wait for INDEX and write.
        page.keyboard.down("z")
        wait_for_gui_draw(page)
        page.evaluate("window.holdDiskDraws = true")
        assert page.evaluate("!adfTransactions.started && !adfTransactions.puts")
        page.keyboard.up("z")
    else:
        page.keyboard.press("z", delay=500)  # Default port 2 joystick fire.
    return start["cck"]


def raw_recording_image(sector):
    # At PAL FAST write speed one turn contains about 101,340 bits. Place
    # sector zero at index and fill the gap with alternating clock pulses.
    bits = 101340
    allocation = (bits + 15) // 16 * 2
    descriptor = pack(">HHII", 0, 1, allocation, bits)
    track = bytes(encode_sector_zero(sector)).ljust(allocation, b"\xaa")
    other_track = b"\x92\x49" * (allocation // 2)
    return b"UAE-1ADF" + pack(">HH", 0, 160) + descriptor * 160 + track + other_track * 159


def wait_for_owner(page, predicate, *, arg=None):
    sample = f"""async input => {{
        const owner = JSON.parse(await observeMachineOwner(false));
        return ({predicate})(owner, input) ? owner : null;
    }}"""
    deadline = monotonic() + 30
    while monotonic() < deadline:
        owner = page.evaluate(sample, arg)
        if owner is not None:
            assert owner["snapshot"]["state"]["cck"] == owner["cck"]
            return owner
        page.wait_for_timeout(150)
    raise AssertionError(f"Machine owner did not satisfy {predicate}")


def pause_at_field(page):
    before = observe_video(page)
    if before["running"]:
        page.keyboard.press("F5")
    return wait_for_video(page, lambda sample: not sample["running"] and not sample["pause_pending"],
                          "waiting for the worker to pause")


def pause_game(page):
    pause_at_field(page)
    return observe_owner(page)


def assert_single_worker(page, errors):
    assert not errors, errors
    observations = page.evaluate("workerReport")
    assert observations["startups"] == 1, observations
    assert not observations["failures"], observations


def check_retired_program_inputs(page, saved):
    unexpected_pickers = []

    def reject_program_picker(chooser):
        unexpected_pickers.append("file chooser")
        chooser.set_files({"name": "retired.bin", "mimeType": "application/octet-stream",
                           "buffer": bytes([0x60, 0xFE])})

    page.on("filechooser", reject_program_picker)
    try:
        for key in ("Control+o", "F12"):
            page.keyboard.press(key)
        page.evaluate('''() => {
            const transfer = new DataTransfer();
            transfer.items.add(new File([new Uint8Array([0x60, 0xFE])], 'retired.bin'));
            document.querySelector('canvas').dispatchEvent(new DragEvent('drop', {
                dataTransfer: transfer, bubbles: true, cancelable: true,
            }));
        }''')
        wait_for_gui_draw(page)
        assert not unexpected_pickers, unexpected_pickers
        check_restored_state(observe_owner(page)["snapshot"], saved)
    finally:
        page.remove_listener("filechooser", reject_program_picker)


def check_same_game_overlap(context, page, url, errors):
    before = observe_owner(page)
    assert before["running"]
    second = start_page(context, url, errors)
    try:
        suspended = wait_for_owner(page, "owner => !owner.running")
        wait_for_owner(second, "owner => !owner.running")
        third = start_page(context, url, errors)
        try:
            wait_for_owner(third, "owner => !owner.running")
            second.close()
            wait_for_gui_draw(page)
            after_one_close = observe_owner(page)
            assert not after_one_close["running"]
            assert after_one_close["cck"] == suspended["cck"]
        finally:
            third.close()
        resumed = wait_for_owner(page, "(owner, cck) => owner.running && owner.cck > cck", arg=suspended["cck"])
        assert resumed["generation"] == before["generation"]
    finally:
        if not second.is_closed():
            second.close()


def persistent_player_context(chromium, executable, profile, *, launch_options=None, visible=False,
                              floppy_frame=False):
    options = (chromium_options(chromium, executable, visible=visible) if launch_options is None else
               fixed_viewport_launch_options(launch_options))
    context = chromium.launch_persistent_context(
        profile, viewport=VIEWPORT, device_scale_factor=VIEWPORT_DEVICE_SCALE_FACTOR,
        accept_downloads=True, **options,
    )
    observe_player_context(context, floppy_frame=floppy_frame)
    return context


def check_packaged_quick_restore(page, rom, first, second, output):
    read = pause_game(page)["snapshot"]
    assert guest_dma_sector(read) == first.read_bytes()[:512]
    (output / "first-disk.json").write_text(json.dumps(read), encoding="utf-8")
    first_id = check_source(read, rom, first, "first", df1_connected=True)
    generation = observe_owner(page)["generation"]
    page.keyboard.press("F9")
    wait_for_gui_draw(page)
    assert observe_owner(page)["generation"] == generation, "Quick Load ran without a saved slot"
    check_restored_state(observe_owner(page)["snapshot"], read)
    wait_for_toolbar_message_to_clear(page)
    transaction = hold_progress_write(page, "quick")
    page.keyboard.press("F6")
    wait_for_held_progress_write(page, transaction)
    assert not toolbar_message_mask(page, toolbar_screenshot(page))[1], "Quick save confirmed before commit"
    finish_progress_write(page, transaction, "release", "commits")
    quick_message = read_progress_saved(page, output / "quick-save-confirmation.png")
    first_slot = check_progress_capture(page, "quick", read)
    reset_progress_write_tracking(page)
    assert first_slot["bases"][first_id] == sha256(first.read_bytes()).hexdigest()
    check_retired_program_inputs(page, read)
    label = drive_label(page)
    second_label = select_disk(page, "DF0 second disk", "replacement before Quick Load")
    changed = observe_owner(page)["snapshot"]
    check_source(changed, rom, second, "second", df1_connected=True)
    assert changed["state"]["cck"] == read["state"]["cck"]
    assert page.evaluate("observedGeneration") == generation

    page.keyboard.press("F9")
    wait_generation(page, generation + 1)
    restored = check_quick_restore_boundary(page, read, generation + 1, output / "quick-restored.json",
                                             running=False)
    check_source(restored, rom, first, first_id, df1_connected=True)
    assert drive_label(page) == label
    assert not observe_owner(page)["running"]

    click(page, "DF1 dropdown")
    click(page, "DF1 first disk")
    read_file_error(page, "DF1 cannot mount first.adf because DF0 already uses the same disk",
                    output / "duplicate-disk-error.png")
    after_duplicate = observe_owner(page)
    assert after_duplicate["generation"] == generation + 1 and not after_duplicate["running"]
    check_restored_state(after_duplicate["snapshot"], restored)
    check_source(after_duplicate["snapshot"], rom, first, first_id, df1_connected=True)

    check_rejected_later_drive_restore(page, second, output, generation + 1)

    empty_label = select_disk(page, "DF0 Eject / Empty", "ejection before saving")
    assert len({label, second_label, empty_label}) == 3
    empty = observe_owner(page)["snapshot"]
    check_empty_drive(empty)
    page.keyboard.press("F6")
    check_progress_capture(page, "quick", empty)
    assert select_disk(page, "DF0 second disk", "reinsertion before Quick Load") == second_label
    page.keyboard.press("F9")
    wait_generation(page, generation + 2)
    restored_empty = check_quick_restore_boundary(page, empty, generation + 2,
                                                  output / "quick-empty-restored.json", running=False)
    check_empty_drive(restored_empty)
    assert drive_label(page) == empty_label
    return {"mounted": first_id, "saved_cck": empty["state"]["cck"], "empty_restored": True}, quick_message


def check_rejected_later_drive_restore(page, second, output, generation):
    downloads = []
    page.on("download", lambda download: downloads.append(download.suggested_filename))
    no_report = storage_panel_region(page)
    click(page, "DF1 dropdown")
    click(page, "DF1 second disk")
    target = wait_for_owner(page, "owner => owner.snapshot.header.association.mounted[1] === 'second'")
    assert target["snapshot"]["header"]["association"]["mounted"] == ["first", "second", None, None]
    page.keyboard.press("F6")
    quick = check_progress_capture(page, "quick", target["snapshot"])
    assert quick["bases"]["second"] == sha256(second.read_bytes()).hexdigest()

    click(page, "DF1 dropdown")
    click(page, "DF1 Eject / Empty")
    wait_for_owner(page, "owner => !owner.snapshot.state.floppy.drives[1].disk_inserted")
    select_disk(page, "DF0 second disk", "DF0 change before rejected Quick Load")
    live = observe_owner(page)
    assert live["generation"] == generation and not live["running"]
    assert live["snapshot"]["header"]["association"]["mounted"] == ["second", None, None, None]

    page.evaluate("Object.assign(adfTransactions, {holdRead: 'second', reads: []})")
    page.keyboard.press("F9")
    page.wait_for_function("adfTransactions.readHeld", timeout=30000)
    assert page.evaluate("adfTransactions.reads") == ["first", "second"]
    during = observe_owner(page)
    assert during["generation"] == generation and not during["running"]
    check_restored_state(during["snapshot"], live["snapshot"])
    assert during["snapshot"]["header"]["association"] == live["snapshot"]["header"]["association"]

    page.evaluate("adfTransactions.abortRead()")
    page.wait_for_function("adfTransactions.readAborts === 1", timeout=30000)
    text = read_file_error(page, "IndexedDB transaction aborted", output / "later-drive-restore-error.png")
    after = observe_owner(page)
    assert after["generation"] == generation and not after["running"]
    check_restored_state(after["snapshot"], live["snapshot"])
    assert after["snapshot"]["header"]["association"] == live["snapshot"]["header"]["association"]
    assert browser_record(page, "progress", [GAME_ID, "quick"]) == quick
    assert storage_panel_region(page) == no_report, "Rejected restore added a runtime storage report"
    assert_no_report_export(page, downloads)

    assert disk_record(page, GAME_ID, "second") is None
    page.keyboard.press("F5")
    checked_guest_read(
        page, output / "embedded-disk-after-rejected-load.json", second.read_bytes()[:512],
        start_cck=live["cck"],
        after_reads=guest_completed_reads(live["snapshot"]),
    )
    assert "DF1" in text and "second" in text, text


def check_pending_disk_commit(page, output, rom, disk, disk_id, original, expected):
    page.wait_for_function("adfTransactions?.held === true", polling=25, timeout=30000)
    assert page.evaluate("adfTransactions.firstWriteDrawsHeld")
    before = observe_video(page)
    assert before["running"] and not before["pause_pending"]
    while_held = wait_for_video(
        page, lambda sample: sample["running"] and sample["field"] > before["field"],
        "waiting for a new field while publication is held",
    )
    assert while_held["cck"] > before["cck"]
    assert page.evaluate("holdDiskDraws && heldDiskFrames.length && adfTransactions.held")
    page.evaluate("resumeDiskDraws()")
    during = pause_game(page)
    assert during["generation"] == before["generation"] and during["cck"] > while_held["cck"]
    held = during["snapshot"]
    check_source(held, rom, disk, disk_id)
    assert held["header"]["read_only"] == [False, True, True, True]
    assert not held["state"]["floppy"]["drives"][0]["write_protected"]
    assert held["state"]["denise"]["frame_cursor"]["field_finished"]
    assert page.evaluate("adfTransactions.held && !adfTransactions.commits")
    assert observe_video(page)["cck"] == during["cck"]

    page.evaluate("adfTransactions.release()")
    page.wait_for_function("adfTransactions.commits === 1", timeout=30000)
    paused = capture_state(page, output / "paused-after-commit.json")
    check_restored_state(paused, held)
    check_restored_state(observe_owner(page)["snapshot"], paused)
    row = disk_record(page, GAME_ID, disk_id)
    assert row is not None and row["base"] == sha256(original).hexdigest()
    assert row["revision"] == 1 and row["request"]
    actual = row["bytes"]
    assert actual != original
    if expected is not None:
        assert actual == expected, "IndexedDB committed different bytes from the full expected image"
    assert page.evaluate("adfTransactions.commits") == 1
    return row


def assert_extended_recordings(original, commits, gates):
    # The first accepted sample keeps the source prefix on the local PAL
    # grid and trims the last source cell. Later gates use the same grid.
    turn, fast = extended_adf.PAL_REVOLUTION_CCK, extended_adf.WRITE_CELL_CCK
    recorded_bits = extended_adf.WRITTEN_CELLS
    start = 12 + 160 * 12
    size = (recorded_bits + 15) // 16 * 2
    raw = original[start:start + size]
    pulses = set(extended_adf.track_pulses(raw, recorded_bits))
    descriptor_end = 12 + 12
    allocation = original[descriptor_end - 8:descriptor_end - 4]
    assert allocation == pack(">I", size)
    descriptors = original[:descriptor_end - 4] + pack(">I", recorded_bits) + original[descriptor_end:start]
    assert len(gates) == len(commits), gates
    for (sector, observed), gate in zip(commits, gates, strict=True):
        written = bytes(2) + encode_sector_zero(sector) + bytes(2)
        phase = gate["first_tick"]
        duration = len(written) * 8 * fast
        assert gate["drive"] == 0 and gate["surface"] == 0, gate
        assert 0 <= phase < turn and gate["ticks"] == duration, gate
        pulses = {tick for tick in pulses if (tick - phase) % turn >= duration}
        pulses.update((phase + index * fast) % turn
                      for index in extended_adf.transition_cells(written, len(written) * 8))
        # Map the complete mounted revolution to the uniform file grid and
        # keep the unused low bits that already existed in the allocation.
        track = bytearray(size)
        track[-1] = raw[-1] & ((1 << (8 - recorded_bits % 8)) - 1)
        for tick in pulses:
            index = ((tick * recorded_bits + turn // 2) // turn - 1) % recorded_bits
            flag = 0x80 >> (index % 8)
            assert not track[index // 8] & flag, ("Overlapping transitions", gate, index)
            track[index // 8] |= flag
        assert track != raw, gate
        expected = descriptors + track + original[start + size:]
        assert observed == expected, f"The ADF differs from the complete expected recording at gate {gate}"


def check_ordered_disk_commits(page, original, first_sector, disk_id, extended, reject_first):
    page.wait_for_function("adfTransactions?.held", polling=25, timeout=30000)
    first_closed = observe_video(page)
    assert first_closed["running"] and page.evaluate("adfTransactions.firstWriteDrawsHeld")
    second_closed = wait_for_video(page, lambda sample: sample["running"] and sample["d0"] == 0x2B
                                   and sample["field"] > first_closed["field"],
                                   "waiting for the second physical write to close")
    assert second_closed["cck"] > first_closed["cck"]
    assert page.evaluate("holdDiskDraws && adfTransactions.started === 1 && adfTransactions.puts === 1")
    page.evaluate("resumeDiskDraws()")
    stopped = pause_at_field(page)
    assert stopped["field_finished"]
    assert page.evaluate("adfTransactions.held && !adfTransactions.commits")
    page.evaluate("adfTransactions.abort()" if reject_first else "adfTransactions.release()")
    page.wait_for_function("typeof adfTransactions.releaseSecond === 'function'")
    first = disk_record(page, GAME_ID, disk_id)
    base = sha256(original).hexdigest()
    if reject_first:
        assert first is None
        assert page.evaluate("adfTransactions.commits === 0 && adfTransactions.aborts === 1")
    else:
        assert first["revision"] == 1 and first["base"] == base
        assert page.evaluate("adfTransactions.commits === 1")
    assert page.evaluate("adfTransactions.puts === 1")
    page.evaluate("adfTransactions.releaseSecond()")
    final_revision = 1 if reject_first else 2
    page.wait_for_function("revision => adfTransactions.commits === revision", arg=final_revision)
    final = disk_record(page, GAME_ID, disk_id)
    assert final["revision"] == final_revision and final["base"] == base and final["request"]
    if first is not None:
        assert final["request"] != first["request"]
    assert observe_video(page)["cck"] == stopped["cck"]
    assert page.evaluate("adfTransactions.started === 2 && adfTransactions.puts === 2")
    second_sector = second_recording_sector(first_sector)
    if extended:
        gates = page.evaluate("takeRecordingGates()")
        assert_extended_recordings(original, [(first_sector, first["bytes"]), (second_sector, final["bytes"])], gates)
    else:
        if first is not None:
            assert first["bytes"] == first_sector + original[512:]
        # The second full track includes the first write's changed final sector
        # byte as well as a different changed byte at offset 173.
        assert final["bytes"] == second_sector + original[512:]
    return final


ADF_TRANSACTIONS = """(() => {
    const put = IDBObjectStore.prototype.put;
    const get = IDBObjectStore.prototype.get;
    const raf = requestAnimationFrame.bind(window);
    window.heldDiskFrames = [];
    window.holdDiskDraws = false;
    window.requestAnimationFrame = callback => raf(time => {
        if (window.holdDiskDraws) heldDiskFrames.push(callback);
        else callback(time);
    });
    window.resumeDiskDraws = () => {
        window.holdDiskDraws = false;
        heldDiskFrames.splice(0).forEach(callback => raf(callback));
    };
    window.diskConsoleErrors = [];
    const originalError = console.error.bind(console);
    console.error = (...args) => { diskConsoleErrors.push(args.join(' ')); originalError(...args); };
    window.adfTransactions = {
        hold: false, held: false, commits: 0, aborts: 0, puts: 0,
        store: 'disks', slot: null, abortCause: null, delayAck: false, confirmations: 0,
        reads: null, holdRead: null, readHeld: false, readAborts: 0,
    };
    const state = window.adfTransactions;
    function holdTransaction(store, key, held, release, abort) {
        state[held] = true;
        let stop;
        state[release] = () => { stop = 'commit'; };
        state[abort] = () => { stop = 'abort'; };
        // Queue a request from an IDB callback so Chromium keeps the real
        // transaction active without holding its acknowledgment alone.
        const keepActive = () => {
            if (stop) {
                state[held] = false;
                if (stop === 'abort') store.transaction.abort();
                return;
            }
            get.call(store, key).addEventListener('success', keepActive, {once: true});
        };
        keepActive();
    }
    window.holdDiskResult = (receiver, message) => {
        if (message.current) {
            state.started = (state.started || 0) + 1;
            if (state.holdSecond && state.started === 2) {
                state.releaseSecond = () => receiver.postMessage(message);
                return true;
            }
        }
        if (message.result === undefined) return false;
        if (message.confirmation) state.confirmations++;
        else if (state.delayAck && Array.isArray(message.result)) {
            state.delayAck = false;
            state.releaseAck = () => receiver.postMessage(message);
            return true;
        }
        return false;
    };
    IDBObjectStore.prototype.get = function(key) {
        const request = get.call(this, key);
        if (this.name !== 'disks' || this.transaction.mode !== 'readonly') return request;
        const disk = key[1];
        state.reads?.push(disk);
        if (state.holdRead === disk) {
            state.holdRead = null;
            this.transaction.addEventListener('abort', () => state.readAborts++, {once: true});
            holdTransaction(this, key, 'readHeld', 'releaseRead', 'abortRead');
        }
        return request;
    };
    IDBObjectStore.prototype.put = function(value, key) {
        const request = put.call(this, value, key);
        if (this.name !== state.store || (state.slot && key[1] !== state.slot)) return request;
        const store = this;
        const transaction = store.transaction;
        state.puts++;
        transaction.addEventListener('complete', () => state.commits++, {once: true});
        transaction.addEventListener('abort', () => {
            state.held = false;
            state.abortCause = transaction.error?.name;
            state.aborts++;
        }, {once: true});
        if (state.hold) {
            state.hold = false;
            holdTransaction(store, key, 'held', 'release', 'abort');
        }
        return request;
    };
})()"""


def disk_record(page, game_id, disk_id):
    row = page.evaluate("""async key => {
        const awaitRequest = request => new Promise((resolve, reject) => {
            request.onsuccess = () => resolve(request.result);
            request.onerror = () => reject(request.error);
        });
        const database = await awaitRequest(indexedDB.open('amiga-player', 1));
        try {
            const store = database.transaction('disks', 'readonly').objectStore('disks');
            const record = await awaitRequest(store.get(key));
            if (record === undefined) return null;
            const {bytes, ...metadata} = record;
            const data = new Uint8Array(bytes);
            let binary = '';
            for (let offset = 0; offset < data.length; offset += 32768) {
                binary += String.fromCharCode(...data.subarray(offset, offset + 32768));
            }
            return {...metadata, bytes: btoa(binary)};
        } finally {
            database.close();
        }
    }""", [game_id, disk_id])
    if row is not None:
        row["bytes"] = decode_base64(row["bytes"])
    return row


def second_recording_sector(first):
    return first[:173] + b"\x6e" + first[174:]


def make_recording_fixture(output, *, extended=False, writable=False, ordered=False):
    source_sector = bytes(range(256)) * 2
    changed_sector = bytes(511) + b"\xf1"
    rom = bytes(disk_recording_rom(changed_sector, guard_recording_edges=extended,
                                   second_payload=second_recording_sector(changed_sector) if ordered else None))
    original = (raw_recording_image(source_sector) if extended else
                source_sector + b"\x93" * (901120 - 512))
    disks = [({"id": "recording", "filename": "recording.adf", "allow_writing": writable}, original)]
    if not extended and not writable:
        disks.append(({"id": "second", "filename": "second.adf"}, b"\x62" * (880 * 1024)))
    game = write_library_fixture(
        output / "library", GAME_ID, "Disk recording", rom, disks=disks,
        mounted=("recording", None, None, None),
    )
    dist = output / "dist"
    build_browser_distribution(dist, game=game, observation=True)
    return dist, game.parent / "kickstarts" / "fixture.rom", game / "disks" / "recording.adf", original, changed_sector


def set_disk_fixture_record(page, disk_id, row):
    encoded = None if row is None else {**row, "bytes": b64encode(row["bytes"]).decode("ascii")}
    page.evaluate("""async ({key, row}) => {
        const request = indexedDB.open('amiga-player', 1);
        const database = await new Promise((resolve, reject) => {
            request.onsuccess = () => resolve(request.result);
            request.onerror = () => reject(request.error);
        });
        try {
            await new Promise((resolve, reject) => {
                const tx = database.transaction('disks', 'readwrite');
                tx.oncomplete = resolve;
                tx.onabort = () => reject(tx.error);
                const store = tx.objectStore('disks');
                if (row === null) store.delete(key);
                else {
                    const bytes = Uint8Array.from(atob(row.bytes), char => char.charCodeAt(0));
                    store.put({...row, bytes}, key);
                }
            });
        } finally {
            database.close();
        }
    }""", {"key": [GAME_ID, disk_id], "row": encoded})
    assert disk_record(page, GAME_ID, disk_id) == row


def committed_disk_before_replacement(page, original):
    row = {
        "base": sha256(original).hexdigest(),
        "revision": 3,
        "request": "fixture-published-revision",
        "bytes": original[:-1] + b"\x5c",
    }
    set_disk_fixture_record(page, "recording", row)
    page.evaluate("Object.assign(adfTransactions, {puts: 0, commits: 0})")
    return row


def check_failed_replacement(page, case, rom, disk, disk_id, old_row, no_report):
    page.wait_for_function("adfTransactions.held", timeout=30000)
    held = observe_owner(page)
    assert held["running"] and not held["pause_pending"]
    check_source(held["snapshot"], rom, disk, disk_id)
    assert storage_panel_region(page) == no_report, "An unsettled write appeared in the console"

    page.evaluate("Object.assign(adfTransactions, {holdFailure: true, holdRead: 'second', observeLookup: 2, reads: []})")
    wakes = page.evaluate("workerReport.wakes")
    click(page, "DF0 dropdown")
    click(page, "DF0 second disk")
    page.wait_for_function("wakes => workerReport.wakes > wakes", arg=wakes)
    # Revocation aborts the original write transaction. Keep its failure reply
    # pending while the read and a replacement mount run through the same page.
    page.wait_for_function("adfTransactions.readHeld", timeout=30000)
    assert page.evaluate("adfTransactions.aborts") == 1
    assert page.evaluate("adfTransactions.reads") == ["second"]
    at_lookup = page.evaluate("adfTransactions.lookup")
    during_read = observe_owner(page)
    for boundary in (at_lookup, during_read):
        assert boundary["generation"] == held["generation"] and boundary["cck"] >= held["cck"]
        check_empty_drive(boundary["snapshot"])
        assert boundary["snapshot"]["header"]["read_only"][0]
    assert disk_record(page, GAME_ID, disk_id) == old_row

    page.evaluate("adfTransactions.abortRead()")
    page.wait_for_function("adfTransactions.readAborts === 1", timeout=30000)
    read_file_error(
        page, "Could not open DF0 (second.adf): Error: IndexedDB transaction aborted",
        case / "replacement-error.png",
    )
    after = pause_game(page)
    assert after["generation"] == held["generation"]
    check_empty_drive(after["snapshot"])
    assert after["snapshot"]["header"]["read_only"][0]
    assert disk_record(page, GAME_ID, disk_id) == old_row
    assert disk_record(page, GAME_ID, "second") is None
    assert page.evaluate("adfTransactions.puts") == 1
    assert page.evaluate("typeof adfTransactions.releaseFailure === 'function'")

    select_disk(page, "DF0 second disk", "retry after the aborted read")
    retry = observe_owner(page)
    check_source(retry["snapshot"], rom, disk.with_name("second.adf"), "second")
    assert retry["generation"] == held["generation"] and not retry["running"]
    assert disk_record(page, GAME_ID, disk_id) == old_row
    assert disk_record(page, GAME_ID, "second") is None
    assert page.evaluate("adfTransactions.puts") == 1
    page.evaluate("adfTransactions.holdFailure = false; adfTransactions.releaseFailure()")
    page.wait_for_function("diskConsoleErrors.some(text => text.includes('recording.adf'))")
    check_one_recording_report(page, case / "recording-report-after-retry.png")
    assert page.evaluate("diskConsoleErrors.filter(text => text.includes('DF0, recording.adf'))") == [
        "Publish disk recording (DF0, recording.adf). The original disk mount is no longer authorized The update did not reach storage."
    ]
    return {"old_revision": old_row["revision"], "replacement_retried": True, "console_reports": 1}


def check_progress_quota(page, client, url, output, disk_id, *, opened_by_script):
    paused = observe_owner(page)
    assert not paused["running"] and not paused["pause_pending"]
    assert paused["snapshot"]["header"]["read_only"][0] is False
    assert browser_record(page, "progress", [GAME_ID, "quick"]) is None
    if not opened_by_script:
        assert page.evaluate("history.length") > 1
    no_report = storage_panel_region(page)
    page.evaluate("Object.assign(adfTransactions, {store: 'progress', slot: 'quick'})")
    origin = url.rstrip("/")
    try:
        page.keyboard.press("F5")
        wait_gameplay_input(page, True)
        page.keyboard.press("F6")
        page.wait_for_function("adfTransactions.abortCause === 'QuotaExceededError'", timeout=30000)
        aborted = observe_owner(page)
        assert aborted["generation"] == paused["generation"] and aborted["running"]
        assert aborted["cck"] > paused["cck"]
        assert disk_record(page, GAME_ID, disk_id) is None
        assert browser_record(page, "progress", [GAME_ID, "quick"]) is None
        assert page.evaluate("adfTransactions.puts") == 1
        assert page.evaluate("adfTransactions.commits") == 0

        deadline = monotonic() + 5
        while storage_panel_region(page) == no_report:
            assert monotonic() < deadline, "The storage error console did not open after the quota abort"
            wait_for_gui_draw(page)
        page.screenshot(path=str(output / "quota-exhaustion.png"))
        assert not toolbar_message_mask(page, toolbar_screenshot(page))[1], "A failed save showed success feedback"
        assert not page.is_closed()
        wait_gameplay_input(page, True)
        advanced = wait_for_owner(page, "(owner, cck) => owner.running && owner.cck > cck", arg=aborted["cck"])
        assert advanced["generation"] == paused["generation"]

        # While running, the Player routes Ctrl+C to the guest. Pause using
        # the ordinary shortcut before copying the report from the canvas.
        page.keyboard.press("F5")
        stopped = wait_for_owner(page, "owner => !owner.running && !owner.pause_pending")
        assert stopped["generation"] == paused["generation"]
        wait_gameplay_input(page, False)
        assert copy_label(page, (25, 721)) == "Storage errors"
        operation = copy_label(page, (35, 745))
        if operation == "Autosave":
            # The console lists failures in time order. Scroll the Quick Save
            # report into view before reading its operation, cause and outcome.
            page.mouse.move(110, 773)
            page.mouse.wheel(0, 1000)
            wait_for_gui_draw(page)
            operation = copy_label(page, (35, 745))
        assert operation == "Quick Save"
        assert "QuotaExceededError" in copy_label(page, (45, 765))
        assert copy_label(page, (45, 785)) == "The update did not reach storage."
        wait_for_gui_draw(page)
        assert observe_owner(page)["cck"] == stopped["cck"]
        page.keyboard.press("F5")
        wait_gameplay_input(page, True)
        resumed = wait_for_owner(page, "(owner, cck) => owner.running && owner.cck > cck", arg=stopped["cck"])
        assert resumed["generation"] == paused["generation"]
        assert page.evaluate("adfTransactions.puts") == 1
        assert browser_record(page, "progress", [GAME_ID, "quick"]) is None

        assert resumed["snapshot"]["state"]["cpu"]["d"][0] == 0x19, "The guest was not waiting for fire"
        page.keyboard.down("z")  # Default port 2 joystick fire.
        try:
            # The guest sets this marker when it sees fire, before arming disk DMA.
            fired = wait_for_video(page, lambda sample: sample["running"] and sample["d0"] == 0x37,
                                   "waiting for the guest to receive joystick fire after the failed Quick Save")
            assert fired["generation"] == resumed["generation"]
        finally:
            page.keyboard.up("z")
        return {"cause": "QuotaExceededError", "running": True, "closed": False, "committed": False,
                "guest_fire_received": True}
    finally:
        if not page.is_closed():
            client.send("Storage.overrideQuotaForOrigin", {"origin": origin})
            client.detach()


def start_quota_page(context, url, errors, kind):
    host = context.new_page()
    if kind == "quota-popup":
        with host.expect_popup() as popup:
            host.evaluate("window.open('about:blank')")
        page = popup.value
    else:
        # A normal tab with history refuses script closure. A script-opened
        # popup has no such restriction.
        host.goto("about:blank#previous")
        page = host
    client = context.new_cdp_session(page)
    # Chromium applies this to the database's first open in the profile.
    client.send("Storage.overrideQuotaForOrigin", {"origin": url.rstrip("/"), "quotaSize": 1})
    page.on("pageerror", lambda error: errors.append(error.stack or str(error)))
    page.goto(url)
    page.bring_to_front()
    wait_generation(page, FIRST_GAME_GENERATION)
    wait_gameplay_input(page, True)
    return page, client


def add_adf_ingress_observation(dist):
    worker = dist / "machine_worker.js"
    source = worker.read_text(encoding="utf-8")
    marker = "            if (replyToOwnerObservation(event.data)) return;\n"
    assert source.count(marker) == 1, "The test worker observation handler changed"
    handler = """            if (event.data?.type === 'observe-adf-ingress') {
                const {id} = event.data;
                try {
                    const value = host_worker_take_adf_observations();
                    postMessage({type: 'owner-observation', id, value});
                } catch (error) {
                    postMessage({type: 'owner-observation', id, error: String(error)});
                }
                return;
            }
"""
    worker.write_text(
        'import {host_worker_take_adf_observations} from "./index.js";\n'
        + source.replace(marker, marker + handler), encoding="utf-8",
    )


def assert_adf_exchange(observations, generation, disk_id, expected, *, replacement=False, error=None):
    phases = ["image", "reply"]
    if replacement:
        phases.insert(0, "replacement-ready")
    assert [entry["phase"] for entry in observations] == phases, [
        {key: value for key, value in entry.items() if key != "bytes"} for entry in observations
    ]
    image, reply = observations[-2:]
    assert image["request"] and all(entry["request"] == image["request"] for entry in observations)
    assert all(entry["generation"] == str(generation) for entry in observations)
    assert image["drive"] == 0 and image["disk"] == disk_id, (image["drive"], image["disk"])
    if replacement:
        ready = observations[0]
        assert ready["drive"] == 0 and ready["disk"] == disk_id, ready
    received = decode_base64(image["bytes"])
    assert len(received) == len(expected), (disk_id, len(received), len(expected))
    assert received == expected, f"The host image for {disk_id} differs from the fixture"
    assert reply["accepted"] is (error is None), reply
    if error is not None:
        assert error in reply["error"], reply
    return image["request"]


def hold_adf_replacement_read(page, generation, option, disk_id, file):
    page.evaluate("""({disk, file}) => Object.assign(adfTransactions, {
        holdRead: disk, observeLookup: file, observeIngress: true, reads: [],
    })""", {"disk": disk_id, "file": file})
    click(page, "DF0 dropdown")
    click(page, option)
    page.wait_for_function("adfTransactions.readHeld", timeout=30000)
    assert page.evaluate("adfTransactions.reads") == [disk_id]
    ready = page.evaluate("adfTransactions.lookupIngress")
    assert len(ready) == 1 and ready[0]["phase"] == "replacement-ready", ready
    assert ready[0]["generation"] == str(generation), ready
    assert ready[0]["drive"] == 0 and ready[0]["disk"] == disk_id, ready
    for boundary in (page.evaluate("adfTransactions.lookup"), observe_owner(page)):
        assert_rejected_adf_boundary(boundary, generation)
    assert page.evaluate("takeAdfIngress()") == [], "The host prepared an image while its read was held"
    return ready[0]


def assert_rejected_adf_boundary(owner, generation):
    assert owner["generation"] == generation and not owner["running"]
    snapshot = owner["snapshot"]
    check_empty_drive(snapshot)
    assert snapshot["header"]["read_only"][0]
    assert snapshot["state"]["floppy"]["drives"][0]["write_protected"]


def wait_for_paused_mount(page, generation, disk_id):
    mounted = wait_for_video(page, lambda sample: sample["df0_disk"] == disk_id,
                             f"waiting to mount {disk_id} on DF0")
    assert mounted["generation"] == generation and not mounted["running"]
    return mounted


def check_browser_adf_ingress(chromium, executable, output, *, visible):
    ordinary_sector = bytes(range(256)) * 2
    extended_sector = bytes(reversed(range(256))) * 2
    ordinary = ordinary_sector + bytes(880 * 1024 - 512 - 4) + b"\xd2\x63\xf0\x19"
    extended = raw_recording_image(extended_sector)
    invalid = b"unsupported ADF"
    decode_error = f"Unsupported ADF length: {len(invalid)} bytes"
    game = write_library_fixture(
        output / "library", GAME_ID, GAME_TITLE, bytes(disk_recording_rom()),
        disks=[({"id": "ordinary", "filename": "ordinary.adf"}, ordinary),
               ({"id": "extended", "filename": "extended.adf"}, extended)],
        mounted=("ordinary", None, None, None),
    )
    dist = output / "dist"
    build_browser_distribution(dist, game=game, observation=True)
    add_adf_ingress_observation(dist)
    rom = game.parent / "kickstarts" / "fixture.rom"
    ordinary_disk = game / "disks" / "ordinary.adf"
    extended_disk = game / "disks" / "extended.adf"
    errors = []
    with serve_distribution(dist) as url, TemporaryDirectory(prefix="chrome-", dir=output) as profile:
        context = persistent_player_context(chromium, executable, profile, visible=visible)
        context.add_init_script(ADF_TRANSACTIONS)
        with observed_context(context, output, "adf-ingress-failure.png"):
            page = start_page(context, url, errors, generation=FIRST_GAME_GENERATION)
            wait_gameplay_input(page, True)
            generation = FIRST_GAME_GENERATION
            requests = [assert_adf_exchange(
                page.evaluate("takeAdfIngress()"), generation - 1, "ordinary", ordinary,
            )]
            initial = checked_guest_read(page, output / "ordinary-launch-dma.json", ordinary_sector)
            check_source(initial, rom, ordinary_disk, "ordinary")
            no_report = storage_panel_region(page)

            select_disk(page, "DF0 second disk", "Extended ADF insertion")
            mounted = wait_for_paused_mount(page, generation, "extended")
            requests.append(assert_adf_exchange(
                page.evaluate("takeAdfIngress()"), generation, "extended", extended, replacement=True,
            ))
            page.keyboard.press("F5")
            read = checked_guest_read(page, output / "extended-mount-dma.json", extended_sector,
                                      start_cck=mounted["cck"], after_reads=mounted["d3"])
            check_source(read, rom, extended_disk, "extended")

            ready = hold_adf_replacement_read(page, generation, "DF0 first disk", "ordinary", 1)
            requests.append(ready["request"])
            page.evaluate("adfTransactions.abortRead()")
            page.wait_for_function("adfTransactions.readAborts === 1", timeout=30000)
            read_error = "Could not open DF0 (ordinary.adf): Error: IndexedDB transaction aborted"
            read_file_error(page, read_error, output / "adf-read-error.png")
            assert_rejected_adf_boundary(observe_owner(page), generation)
            assert storage_panel_region(page) == no_report, "Read failure produced a runtime storage report"
            assert page.evaluate("workerReport.adfMessages") == []
            remaining = page.evaluate("takeAdfIngress()")
            assert all(entry["phase"] != "image" for entry in remaining), "Aborted read supplied an image for preparation"
            assert len(remaining) <= 1 and all(
                entry["phase"] == "reply" and entry["accepted"] is False
                and entry["request"] == ready["request"] and entry["generation"] == str(generation)
                for entry in remaining
            ), remaining
            assert disk_record(page, GAME_ID, "ordinary") is None

            select_disk(page, "DF0 second disk", "reinsertion before malformed image")
            reinserted = wait_for_paused_mount(page, generation, "extended")
            check_source(observe_owner(page)["snapshot"], rom, extended_disk, "extended")
            requests.append(assert_adf_exchange(
                page.evaluate("takeAdfIngress()"), generation, "extended", extended, replacement=True,
            ))
            page.keyboard.press("F5")
            checked_guest_read(page, output / "extended-reinsert-dma.json", extended_sector,
                               start_cck=reinserted["cck"], after_reads=reinserted["d3"])
            bad_row = {"base": sha256(ordinary).hexdigest(), "revision": 1,
                       "request": "fixture-malformed-image", "bytes": invalid}
            set_disk_fixture_record(page, "ordinary", bad_row)
            ready = hold_adf_replacement_read(page, generation, "DF0 first disk", "ordinary", 1)
            page.evaluate("adfTransactions.releaseRead()")
            read_file_error(page, f"Could not open DF0 (ordinary.adf): {decode_error}",
                            output / "adf-decode-error.png")
            assert_rejected_adf_boundary(observe_owner(page), generation)
            entries = [ready, *page.evaluate("takeAdfIngress()")]
            requests.append(assert_adf_exchange(
                entries, generation, "ordinary", invalid, replacement=True, error=decode_error,
            ))
            assert storage_panel_region(page) == no_report, "Decode failure produced a runtime storage report"
            assert page.evaluate("workerReport.adfMessages") == []
            assert disk_record(page, GAME_ID, "ordinary") == bad_row

            set_disk_fixture_record(page, "ordinary", None)
            select_disk(page, "DF0 first disk", "retry with the valid ordinary ADF")
            retried = wait_for_paused_mount(page, generation, "ordinary")
            requests.append(assert_adf_exchange(
                page.evaluate("takeAdfIngress()"), generation, "ordinary", ordinary, replacement=True,
            ))
            page.keyboard.press("F5")
            final = checked_guest_read(page, output / "ordinary-retry-dma.json", ordinary_sector,
                                       start_cck=retried["cck"], after_reads=retried["d3"])
            check_source(final, rom, ordinary_disk, "ordinary")
            assert len(set(requests)) == len(requests), requests
            assert page.evaluate("workerReport.adfMessages") == []
            assert page.evaluate("adfTransactions.puts") == 1, "Only the injected fixture record should be written"
            assert disk_record(page, GAME_ID, "extended") is None
            assert storage_panel_region(page) == no_report
            assert_single_worker(page, errors)
    return {"ordinary_bytes": len(ordinary), "extended_bytes": len(extended),
            "read_aborts": 1, "decode_rejections": 1}


DISK_WRITE_VARIANTS = ("ordinary", "extended", "aborted", "replacement", "ordered-ordinary",
                       "ordered-extended", "ordered-aborted", "quota-tab", "quota-popup", "image-ingress")


def extended_screen_color(page, output):
    screenshot = page.locator("#amiga_canvas").screenshot(path=output)
    with Image.open(BytesIO(screenshot)) as image:
        game_area = image.convert("RGB").crop((50, 200, 850, 620))
        return max(game_area.getcolors(game_area.width * game_area.height))[1]


def wait_for_extended_sample(page, accept, description, *, trigger=None):
    deadline = monotonic() + 30
    observation = None
    while monotonic() < deadline:
        observation = observe_video(page)
        if accept(observation):
            return observation
        if trigger is not None and observation["cck"] - trigger > extended_adf.GUEST_BUDGET_CCK:
            phase = extended_adf.PHASES.get(observation["d2"], f'D2={observation["d2"]:#x}')
            raise AssertionError(f"Extended ADF guest exceeded its CCK budget in {phase}: {observation}")
        page.wait_for_timeout(40)
    raise AssertionError(f"Chromium watchdog expired waiting for {description}: {observation}")


def assert_short_recording_disk(snapshot, rom, disk, protected):
    check_source(snapshot, rom, disk, "recording")
    assert snapshot["header"]["read_only"] == [protected, True, True, True]
    drive = snapshot["state"]["floppy"]["drives"][0]
    assert drive["write_protected"] == protected
    assert drive["motor_on"] and drive["selected"]
    assert drive["cylinder"] == drive["side"] == 0
    assert drive["spindle_speed"] == 2 * drive["clock_hz"], "DF0 is still spinning up"


def check_short_extended_recording(chromium, executable, output, *, visible):
    original = extended_adf.image(extended_adf.ORIGINAL_TRACK)
    game = write_library_fixture(
        output / "library", GAME_ID, "Disk recording", extended_adf.recording_rom(),
        disks=[({"id": "recording", "filename": "recording.adf", "allow_writing": False}, original)],
        mounted=("recording", None, None, None),
    )
    rom = game.parent / "kickstarts" / "fixture.rom"
    disk = game / "disks" / "recording.adf"
    dist = output / "dist"
    build_browser_distribution(dist, game=game, observation=True)
    results = {}
    with serve_distribution(dist) as url:
        for protected in (True, False):
            mode = "protected" if protected else "writable"
            case = output / mode
            case.mkdir()
            with TemporaryDirectory(prefix="chrome-", dir=case) as profile:
                context = persistent_player_context(chromium, executable, profile, visible=visible)
                context.add_init_script(ADF_TRANSACTIONS)
                errors = []
                with observed_context(context, case):
                    results[mode] = run_short_extended_recording(
                        context, url, errors, case, rom, disk, original, protected,
                    )
    return results


def run_short_extended_recording(context, url, errors, case, rom, disk, original, protected):
    page = start_page(context, url, errors, generation=FIRST_GAME_GENERATION)
    wait_gameplay_input(page, True)
    if not protected:
        click(page, "DF0 Read only")
        wait_for_owner(page, "owner => !owner.snapshot.header.read_only[0]")

    wait_for_extended_sample(page, lambda sample: sample["d2"] == extended_adf.READY, "DF0 ready")
    before = capture_state(page, case / "before.json")
    assert_short_recording_disk(before, rom, disk, protected)
    assert before["state"]["cpu"]["d"][2] == extended_adf.READY
    assert not before["state"]["paula"]["interrupts"]["intreq"] & 2, "Stale DSKBLK before trigger"
    assert extended_screen_color(page, case / "before.png") == (51, 51, 51)
    first_pulses = page.evaluate("observeDf0TrackZero()")
    assert first_pulses == extended_adf.original_pulses()
    row_before = disk_record(page, GAME_ID, "recording")
    puts_before = page.evaluate("adfTransactions.puts")
    assert row_before is None and puts_before == 0
    page.evaluate("adfTransactions.hold = true")
    page.evaluate("startRecordingGateObservation()")

    before_fire = observe_video(page)
    page.keyboard.down("z")
    try:
        fired = wait_for_extended_sample(page, lambda sample: sample["d2"] in extended_adf.PHASES, "fire")
    finally:
        page.keyboard.up("z")
    try:
        finished = wait_for_extended_sample(
            page, lambda sample: sample["d2"] in (extended_adf.COMPLETED, extended_adf.MISMATCH),
            "guest write and read comparison", trigger=fired["cck"],
        )
        rendered = wait_for_extended_sample(
            page, lambda sample: (sample["picture_field"] or 0) > finished["field"], "fresh picture",
        )
    except AssertionError:
        capture_state(page, case / "incomplete.json")
        raise
    wait_for_gui_draw(page)
    color = extended_screen_color(page, case / "result.png")
    after = capture_state(page, case / "terminal.json")
    assert_short_recording_disk(after, rom, disk, protected)
    cpu = after["state"]["cpu"]
    ram = decode_base64(after["state"]["physical_memory"]["chip_ram"])
    start = extended_adf.READ_ADDRESS
    readback = ram[start:start + 2 * extended_adf.READ_WORDS]
    clocks = extended_adf.guest_clocks(ram)
    gates = page.evaluate("takeRecordingGates()")
    timing = {"before_fire": before_fire["cck"], "trigger_seen": fired["cck"],
              "terminal_seen": finished["cck"], "picture": rendered["picture_cck"], "guest": clocks}
    (case / "timing.json").write_text(json.dumps(timing, indent=2), encoding="utf-8")
    assert finished["d2"] == cpu["d"][2] == extended_adf.COMPLETED and color == (0, 0, 255), (
        finished, color, readback.hex(), timing,
    )
    assert len(clocks) == 6 and list(clocks.values()) == sorted(set(clocks.values())), clocks
    assert clocks["result"] - clocks["trigger"] <= extended_adf.GUEST_BUDGET_CCK, clocks
    assert bool(cpu["d"][1] & 8) == (not protected), f"Unexpected CIA-A PA3: {cpu['d'][1]:#04x}"
    assert readback == (extended_adf.PROTECTED_READ if protected else extended_adf.WRITABLE_READ)
    final_pulses = page.evaluate("observeDf0TrackZero()")

    if protected:
        assert final_pulses == first_pulses, "Protected recording changed the live raw revolution"
        assert gates == []
        assert disk_record(page, GAME_ID, "recording") == row_before
        assert page.evaluate("adfTransactions.puts === 0 && adfTransactions.commits === 0")
    else:
        assert readback != extended_adf.PROTECTED_READ
        assert final_pulses == extended_adf.recorded_pulses()
        assert len(gates) == 1 and gates[0]["drive"] == gates[0]["surface"] == 0, gates
        gate = gates[0]
        assert gate["ticks"] == extended_adf.WRITE_WORDS * 16 * extended_adf.WRITE_CELL_CCK, gate
        first = gate["first_tick"] * extended_adf.TRACK_CELLS / extended_adf.PAL_REVOLUTION_CCK
        last = first + gate["ticks"] * extended_adf.TRACK_CELLS / extended_adf.PAL_REVOLUTION_CCK
        assert 95 < first < 160 and 224 < last < 296, gate
        page.wait_for_function("adfTransactions.held && adfTransactions.puts === 1", timeout=30000)
        assert page.evaluate("adfTransactions.commits") == 0
        page.evaluate("adfTransactions.release()")
        page.wait_for_function("adfTransactions.commits === 1", timeout=30000)
        row = disk_record(page, GAME_ID, "recording")
        assert row["bytes"] == extended_adf.recorded_image()
        assert row["base"] == sha256(original).hexdigest() and row["revision"] == 1 and row["request"]
        assert page.evaluate("adfTransactions.puts") == 1
    assert disk.read_bytes() == original
    assert_single_worker(page, errors)
    return {**timing, "recording_gates": gates, "puts": page.evaluate("adfTransactions.puts")}


def check_browser_disk_write_back(chromium, executable, output, *, visible=True, variants=DISK_WRITE_VARIANTS):
    output.mkdir(parents=True, exist_ok=True)
    results = {}
    fixtures = {}
    for variant in variants:
        case = output / variant
        case.mkdir()
        if variant == "image-ingress":
            results[variant] = check_browser_adf_ingress(chromium, executable, case, visible=visible)
            continue
        if variant == "extended":
            short_recording = check_short_extended_recording(chromium, executable, case / "short", visible=visible)
        ordered = variant.startswith("ordered-")
        extended = variant in ("extended", "ordered-extended")
        quota_case = variant.startswith("quota-")
        fixture = (extended, quota_case, ordered)
        if fixture not in fixtures:
            fixtures[fixture] = make_recording_fixture(case, extended=extended, writable=quota_case, ordered=ordered)
        dist, rom, disk, original, changed_sector = fixtures[fixture]
        expected = None if extended else changed_sector + original[512:]
        with serve_distribution(dist) as url, TemporaryDirectory(prefix="chrome-", dir=case) as profile:
            context = persistent_player_context(chromium, executable, profile, visible=visible)
            context.add_init_script(ADF_TRANSACTIONS)
            errors = []
            with observed_context(context, case, "write-back-failure.png"):
                if quota_case:
                    page, client = start_quota_page(context, url, errors, variant)
                    pause_at_guest_write_trigger(page, case / "before-quota-recording.json")
                    results[variant] = check_progress_quota(
                        page, client, url, case, "recording", opened_by_script=variant == "quota-popup",
                    )
                    continue
                page = start_page(context, url, errors)
                downloads = []
                page.on("download", lambda download: downloads.append(download.suggested_filename))
                wait_generation(page, FIRST_GAME_GENERATION)
                wait_gameplay_input(page, True)
                before_protected = pause_at_guest_write_trigger(page, case / "before-protected-recording.json")
                no_report = storage_panel_region(page)
                if variant == "ordinary":
                    page.keyboard.press("F6")
                    check_progress_capture(page, "quick", before_protected)
                protected = before_protected
                if variant != "extended":
                    trigger_cck = resume_guest_for_recording(page)
                    source_sector = bytes(range(256)) * 2
                    protected = checked_guest_recording(page, case / "protected.json", source_sector, True,
                                                        start_cck=trigger_cck)
                disk_id = check_source(protected, rom, disk, "recording")
                assert disk_record(page, GAME_ID, disk_id) is None
                assert page.evaluate("adfTransactions.puts") == 0

                if variant == "replacement":
                    old_row = committed_disk_before_replacement(page, original)
                click(page, "DF0 Read only")
                toggled = wait_for_owner(page, "owner => owner.snapshot.header.read_only[0] === false")
                check_source(toggled["snapshot"], rom, disk, disk_id)
                assert not toggled["snapshot"]["state"]["floppy"]["drives"][0]["write_protected"]
                generation = toggled["generation"]
                click(page, "Reset")
                wait_generation(page, generation + 1)
                writable = pause_at_guest_write_trigger(page, case / "before-writable-recording.json")
                assert writable["header"]["read_only"][0] is False
                page.evaluate("delay => Object.assign(adfTransactions, {hold: true, delayAck: delay})",
                              variant == "ordinary")
                page.evaluate("hold => adfTransactions.holdSecond = hold", ordered)
                if extended:
                    page.evaluate("startRecordingGateObservation()")
                if variant == "aborted":
                    before_write = disk_record(page, GAME_ID, disk_id)
                trigger_cck = resume_guest_for_recording(page, hold_draws=ordered or variant in ("ordinary", "extended"))
                if variant == "replacement":
                    results[variant] = check_failed_replacement(page, case, rom, disk, disk_id, old_row, no_report)
                    assert_no_report_export(page, downloads)
                    assert_single_worker(page, errors)
                    continue
                if variant == "aborted":
                    page.wait_for_function("adfTransactions.held", timeout=30000)
                    held = observe_video(page)
                    assert page.evaluate("adfTransactions.started === 1 && adfTransactions.puts === 1")
                    page.evaluate("adfTransactions.abort()")
                    page.wait_for_function("adfTransactions.aborts === 1", timeout=30000)
                    aborted = observe_video(page)
                    failed = checked_guest_recording(page, case / "aborted.json", changed_sector, False,
                                                     start_cck=trigger_cck)
                    check_source(failed, rom, disk, disk_id)
                    page.wait_for_function("""diskConsoleErrors.some(text => text.includes('DF0, recording.adf')
                        && text.includes('The update did not reach storage.'))""", timeout=30000)
                    settled = observe_video(page)
                    assert disk_record(page, GAME_ID, disk_id) == before_write is None
                    assert page.evaluate("""!adfTransactions.held && adfTransactions.started === 1
                        && adfTransactions.puts === 1 && adfTransactions.aborts === 1
                        && adfTransactions.commits === 0"""), "Unexpected outcome for the aborted write"
                    assert disk.read_bytes() == original
                    (case / "aborted-publication.json").write_text(json.dumps({
                        "start_cck": trigger_cck,
                        "held_after_first_put_cck": held["cck"],
                        "abort_observed_cck": aborted["cck"],
                        "guest_read_paused_cck": failed["state"]["cck"],
                        "failure_report_observed_cck": settled["cck"],
                    }), encoding="utf-8")
                    assert_single_worker(page, errors)
                    results[variant] = {"attempts": 1, "committed": False}
                    continue

                if ordered:
                    committed = check_ordered_disk_commits(
                        page, original, changed_sector, disk_id, extended, variant == "ordered-aborted",
                    )
                else:
                    committed = check_pending_disk_commit(page, case, rom, disk, disk_id, original, expected)
                commit = observe_video(page)
                if variant == "ordinary":
                    page.wait_for_function("adfTransactions.confirmations >= 1", timeout=30000)
                    assert page.evaluate("adfTransactions.confirmations") >= 1
                    assert storage_panel_region(page) == no_report, "Committed write produced a false report"
                    select_disk(page, "DF0 Eject / Empty", "ejection after confirmed write")
                    before_ack = observe_owner(page)["snapshot"]
                    check_empty_drive(before_ack)
                    page.evaluate("adfTransactions.releaseAck()")
                    wait_for_gui_draw(page)
                    check_restored_state(observe_owner(page)["snapshot"], before_ack)
                    assert page.evaluate("adfTransactions.puts") == 1
                    assert storage_panel_region(page) == no_report, "Delayed acknowledgment produced a false report"
                    assert_no_report_export(page, downloads)
                if extended and not ordered:
                    gates = page.evaluate("takeRecordingGates()")
                    assert_extended_recordings(original, [(changed_sector, committed["bytes"])], gates)
                assert disk.read_bytes() == original
                assert_single_worker(page, errors)

            reopened_context = persistent_player_context(chromium, executable, profile, visible=visible)
            with observed_context(reopened_context, case, "reopen-failure.png"):
                page = start_page(reopened_context, url, errors)
                row = disk_record(page, GAME_ID, "recording")
                assert row == committed
                initial = observe_video(page)
                assert disk.read_bytes() == original
                if variant == "ordinary":
                    assert not initial["running"]
                    load_library_quick(page)
                    wait_generation(page, initial["generation"] + 1)
                    restored = check_quick_restore_boundary(
                        page, before_protected, initial["generation"] + 1, case / "older-quick-restore.json",
                    )
                    check_source(restored, rom, disk, disk_id)
                else:
                    # Longer recordings can leave an Autosave in the Library
                    # on cold reopen. Start from the package's original setup
                    # and require the same first generation and guest readback.
                    if browser_record(page, "progress", [GAME_ID, "auto"]) is not None:
                        assert not initial["running"]
                        click(page, "Library Reset")
                    wait_generation(page, FIRST_GAME_GENERATION)
                wait_gameplay_input(page, True)
                pause_at_guest_write_trigger(page, case / "before-reopened-recording.json")
                trigger_cck = resume_guest_for_recording(page)
                final_sector = second_recording_sector(changed_sector) if ordered else changed_sector
                reopened = checked_guest_recording(page, case / "reopened.json", final_sector, True,
                                                   start_cck=trigger_cck)
                check_source(reopened, rom, disk, "recording")
                assert_single_worker(page, errors)
                results[variant] = sha256(row["bytes"]).hexdigest()
                (case / "committed-reopen.json").write_text(json.dumps({
                    "revision": row["revision"], "request": row["request"],
                    "committed_bytes_sha256": results[variant],
                    "events": [
                        {"event": "committed", "generation": commit["generation"], "cck": commit["cck"]},
                        {"event": "reopened", "generation": initial["generation"], "cck": initial["cck"]},
                    ],
                }), encoding="utf-8")
                if variant == "extended":
                    results[variant] = {"short": short_recording, "reopened": results[variant]}
    from browser_storage_owner import check_storage_reservations

    if "ordinary" in results:
        results["reservations"] = check_storage_reservations(
            chromium, executable, fixtures[(False, False, False)][0], visible=visible,
        )
    return results


def assert_no_report_export(page, downloads):
    assert not downloads, f"The browser started unexpected downloads: {downloads}"
    assert page.evaluate("async () => Array.fromAsync((await navigator.storage.getDirectory()).keys())") == []


def browser_record(page, store, key):
    return page.evaluate("""async ({store, key}) => {
        const awaitRequest = request => new Promise((resolve, reject) => {
            request.onsuccess = () => resolve(request.result);
            request.onerror = () => reject(request.error);
        });
        const database = await awaitRequest(indexedDB.open('amiga-player', 1));
        try {
            const objectStore = database.transaction(store, 'readonly').objectStore(store);
            return key === null ? await awaitRequest(objectStore.getAllKeys()) :
                (await awaitRequest(objectStore.get(key))) ?? null;
        } finally {
            database.close();
        }
    }""", {"store": store, "key": key})


def load_library_quick(page):
    # The fixture has no named states. The autosave row, when present, is
    # listed above the quick slot. Row controls precede the localized date.
    has_auto = browser_record(page, "progress", [GAME_ID, "auto"]) is not None
    click(page, (160, 115 if has_auto else 92))


def wait_for_progress(page, slot, expected_cck=None, *, association=None):
    key = [GAME_ID, slot]
    for _ in range(60):
        row = browser_record(page, "progress", key)
        if row is not None:
            saved = json.loads(row["document"])
            clock_matches = expected_cck is None or saved["state"]["cck"] == expected_cck
            media_match = association is None or saved["header"]["association"] == association
            if clock_matches and media_match:
                return row, saved
        page.wait_for_timeout(200)
    raise AssertionError(f"Progress slot {slot} did not publish the expected capture")


def check_progress_capture(page, slot, captured):
    row, saved = wait_for_progress(
        page, slot, captured["state"]["cck"], association=captured["header"]["association"],
    )
    check_restored_state(saved, captured)
    check_standard_encoding(page, saved)
    assert row["timestamp"].endswith("Z")
    return row


def ordinary_slots(page):
    return {slot for game, slot in browser_record(page, "progress", None)
            if game == GAME_ID and slot.startswith("save-")}


def hold_progress_write(page, slot):
    return page.evaluate("""slot => {
        const {puts, commits, aborts} = adfTransactions;
        Object.assign(adfTransactions, {store: 'progress', slot, hold: true});
        return {puts, commits, aborts};
    }""", slot)


def wait_for_held_progress_write(page, before):
    page.wait_for_function("adfTransactions.held", timeout=30000)
    assert page.evaluate("() => adfTransactions.puts") == before["puts"] + 1
    assert page.evaluate("() => adfTransactions.commits") == before["commits"]
    assert page.evaluate("() => adfTransactions.aborts") == before["aborts"]


def finish_progress_write(page, before, action, counter):
    page.evaluate("action => adfTransactions[action]()", action)
    page.wait_for_function("([counter, count]) => adfTransactions[counter] === count",
                           arg=(counter, before[counter] + 1), timeout=30000)
    assert not page.evaluate("adfTransactions.held")


def reset_progress_write_tracking(page):
    page.evaluate("Object.assign(adfTransactions, {store: 'disks', slot: null})")


def create_ordinary_save(page, snapshot, *, confirmation=None):
    before = ordinary_slots(page)
    if confirmation is not None:
        wait_for_toolbar_message_to_clear(page)
        transaction = hold_progress_write(page, None)
    click(page, "Save progress")
    if confirmation is not None:
        wait_for_held_progress_write(page, transaction)
        assert not toolbar_message_mask(page, toolbar_screenshot(page))[1], "Save confirmed before commit"
        finish_progress_write(page, transaction, "release", "commits")
        screenshot, quick_message = confirmation
        ordinary_message = read_progress_saved(page, screenshot)
        assert matches_toolbar_message(ordinary_message, quick_message), "Save and Quick save labels differ"
    for _ in range(60):
        created = ordinary_slots(page) - before
        if created:
            assert len(created) == 1, created
            slot, = created
            record = check_progress_capture(page, slot, snapshot)
            if confirmation is not None:
                reset_progress_write_tracking(page)
            return slot, record
        page.wait_for_timeout(200)
    raise AssertionError("Save did not create an ordinary progress entry")


def assert_no_autosave_confirmation(page, message, screenshot):
    image = toolbar_screenshot(page)
    _, mask = toolbar_message_mask(page, image)
    if matches_toolbar_message(mask, message):
        screenshot.write_bytes(image)
        raise AssertionError("The Game toolbar displayed Progress saved for an autosave")


def check_ordinary_and_autosave(page, sectors, output, quick_message):
    select_disk(page, "DF0 first disk", "first ordinary save disk")
    first_mount = observe_video(page)
    page.keyboard.press("F5")
    first_state = checked_guest_read(page, output / "ordinary-first.json", sectors[0],
                                     start_cck=first_mount["cck"], after_reads=first_mount["d3"])
    first_id, first = create_ordinary_save(
        page, first_state, confirmation=(output / "ordinary-save-confirmation.png", quick_message),
    )

    select_disk(page, "DF0 third disk", "second ordinary save disk")
    third_mount = observe_video(page)
    page.keyboard.press("F5")
    second_state = checked_guest_read(page, output / "ordinary-second.json", sectors[2],
                                      start_cck=third_mount["cck"], after_reads=third_mount["d3"])
    second_id, second = create_ordinary_save(page, second_state)
    assert first_id != second_id and first != second
    assert first["timestamp"] == second["timestamp"], "Same-second saves lost the controlled UTC sample"
    assert {first_id, second_id} <= ordinary_slots(page)

    initial_auto = browser_record(page, "progress", [GAME_ID, "auto"])
    second_cck = second_state["state"]["cck"]
    select_disk(page, "DF0 second disk", "autosave disk")
    wait_for_toolbar_message_to_clear(page)
    enabled_drive = drive_label(page)
    transaction = hold_progress_write(page, "auto")
    page.keyboard.press("F5")
    wait_for_video(page, lambda sample: sample["running"] and sample["cck"] > second_cck,
                   "waiting for the autosave session to run")
    unexpected = output / "unexpected-autosave-confirmation.png"
    for _ in range(2):
        wait_for_held_progress_write(page, transaction)
        wait_for_gui_draw(page)
        assert drive_label(page) != enabled_drive, "The held autosave did not disable the drive selector"
        assert_no_autosave_confirmation(page, quick_message, unexpected)
        finish_progress_write(page, transaction, "release", "commits")
        # Keep sampling after commit until the visible controls confirm Game
        # processed the reply. The drive selector is disabled while saving.
        deadline = monotonic() + 5
        while monotonic() < deadline:
            enabled = drive_label(page) == enabled_drive
            assert_no_autosave_confirmation(page, quick_message, unexpected)
            if enabled:
                break
            wait_for_gui_draw(page)
        else:
            raise AssertionError("The drive selector stayed disabled after the autosave")
        auto = browser_record(page, "progress", [GAME_ID, "auto"])
        assert auto is not None and auto != initial_auto
        auto_document = json.loads(auto["document"])
        if guest_dma_sector(auto_document) == sectors[1]:
            break
        initial_auto = auto
        transaction = hold_progress_write(page, "auto")
    else:
        raise AssertionError("Running in Game did not autosave the second disk's marker")
    after = pause_game(page)["snapshot"]
    assert first_state["state"]["cck"] < second_cck
    assert second_cck < auto_document["state"]["cck"] <= after["state"]["cck"]
    check_standard_encoding(page, auto_document)
    assert auto_document["header"]["association"]["mounted"] == ["second", None, None, None]
    assert guest_completed_reads(auto_document) > guest_completed_reads(second_state)
    assert guest_dma_sector(auto_document) == sectors[1]
    assert browser_record(page, "progress", [GAME_ID, "auto"]) == auto
    reset_progress_write_tracking(page)
    return (first_id, first), auto, (second_id, second)


def check_failed_autosave(page, expected, message, output):
    wait_for_toolbar_message_to_clear(page)
    no_report = storage_panel_region(page)
    transaction = hold_progress_write(page, "auto")
    page.keyboard.press("F5")
    wait_for_held_progress_write(page, transaction)
    unexpected = output / "unexpected-aborted-autosave-confirmation.png"
    assert_no_autosave_confirmation(page, message, unexpected)
    finish_progress_write(page, transaction, "abort", "aborts")
    for _ in range(40):
        assert_no_autosave_confirmation(page, message, unexpected)
        if storage_panel_region(page) != no_report:
            break
        page.wait_for_timeout(100)
    else:
        raise AssertionError("The aborted autosave did not produce a storage report")
    pause_game(page)
    assert_no_autosave_confirmation(page, message, unexpected)
    assert browser_record(page, "progress", [GAME_ID, "auto"]) == expected
    click(page, "Storage Show")
    page.screenshot(path=str(output / "autosave-storage-report.png"))
    for point, expected_text in (
        ((25, 721), "Storage errors"),
        ((35, 745), "Autosave"),
        ((45, 765), "Error: IndexedDB transaction aborted"),
        ((45, 785), "The update did not reach storage."),
    ):
        assert copy_label(page, point) == expected_text
    click(page, "Storage Hide")
    reset_progress_write_tracking(page)


def check_failed_quick_overwrite(page, expected, snapshot):
    assert json.loads(expected["document"])["state"]["cck"] != snapshot["state"]["cck"]
    transaction = hold_progress_write(page, "quick")
    page.keyboard.press("F6")
    wait_for_held_progress_write(page, transaction)
    finish_progress_write(page, transaction, "abort", "aborts")
    assert browser_record(page, "progress", [GAME_ID, "quick"]) == expected
    assert page.evaluate("adfTransactions.puts") == transaction["puts"] + 1
    check_restored_state(observe_owner(page)["snapshot"], snapshot)
    reset_progress_write_tracking(page)


def control_worker_utc(context):
    timestamp_ms = int(time()) * 1000

    def append_time(route):
        response = route.fetch()
        route.fulfill(response=response, body=f"Date.now = () => {timestamp_ms};\n" + response.text())

    context.route("**/machine_worker.js", append_time)


def check_prepared_start(chromium, executable, output, game, saved, *, visible):
    states = game / "initial_states"
    states.mkdir()
    state_id = "start-0123456789ABCDEF"
    document = states / f"{state_id}.json"
    document.write_text(json.dumps(saved), encoding="utf-8")
    manifest_path = game / "game.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    manifest["start_states"] = [{"id": state_id, "name": "Opening"}]
    manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
    site = output / "prepared-dist"
    build_browser_distribution(site, game=game, observation=True)
    with serve_distribution(site) as url, TemporaryDirectory(prefix="prepared-", dir=output) as profile:
        context = persistent_player_context(chromium, executable, profile, visible=visible)
        errors = []
        with observed_context(context, output, "start-state-failure.png"):
            page = start_page(context, url, errors)
            before = observe_owner(page)
            assert before["generation"] + 1 == FIRST_GAME_GENERATION and not before["running"]
            assert browser_record(page, "progress", None) == []
            preview_area = {"x": 20, "y": 120, "width": 350, "height": 260}
            before_preview = page.screenshot(clip=preview_area)
            click(page, (86, 92))  # Preview next to the Opening start state.
            after_preview = observe_owner(page)
            assert after_preview["generation"] == before["generation"] and not after_preview["running"]
            check_restored_state(after_preview["snapshot"], before["snapshot"])
            assert page.screenshot(clip=preview_area) != before_preview, "Preview did not display the saved image"
            page.screenshot(path=str(output / "prepared-start-preview.png"))
            click(page, (143, 92))  # Load the same named start state.
            wait_generation(page, FIRST_GAME_GENERATION)
            check_quick_restore_boundary(page, saved, FIRST_GAME_GENERATION, output / "prepared-opened.json")
            assert_single_worker(page, errors)
    return True


def load_restarted_disk_progress(page, control, record, disk, sector, output):
    generation = observe_video(page)["generation"] + 1
    saved = json.loads(record["document"])
    click(page, control)
    wait_generation(page, generation)
    wait_for_fresh_sector(page, output, sector, start_cck=saved["state"]["cck"],
                          after_reads=guest_completed_reads(saved))
    restored = check_quick_restore_boundary(page, saved, generation, output)
    assert restored["header"]["association"]["mounted"] == [disk, None, None, None]
    assert guest_dma_sector(restored) == sector


def check_progress_restart(chromium, executable, output, *, visible=True):
    output.mkdir(parents=True, exist_ok=True)
    contents = [bytes([byte]) * (880 * 1024) for byte in (0x31, 0xA6, 0x73)]
    sectors = [image[:512] for image in contents]
    disks = [({"id": label, "filename": f"{label}.adf"}, image)
             for label, image in zip(("first", "second", "third"), contents, strict=True)]
    game = write_library_fixture(
        output / "library", GAME_ID, GAME_TITLE, bytes(disk_recording_rom()), disks=disks,
        mounted=("first", None, None, None), configuration={"drives": [True, True, False, False]},
    )
    dist = output / "dist"
    build_browser_distribution(dist, game=game, observation=True)
    rom = game.parent / "kickstarts" / "fixture.rom"
    first, second = [game / "disks" / f"{name}.adf" for name in ("first", "second")]
    errors = []
    with serve_distribution(dist) as url, TemporaryDirectory(prefix="chrome-", dir=output) as profile:
        context = persistent_player_context(chromium, executable, profile, visible=visible)
        context.add_init_script(ADF_TRANSACTIONS)
        control_worker_utc(context)
        with observed_context(context, output):
            page = context.new_page()
            page.emulate_media(color_scheme="dark")
            page.on("pageerror", lambda error: errors.append(error.stack or str(error)))
            with page.expect_response(lambda response: urlparse(response.url).path.endswith("/index.wasm")) as wasm:
                page.goto(url)
            wait_generation(page, FIRST_GAME_GENERATION)
            wait_gameplay_input(page, True)
            wait_for_fresh_sector(page, output / "first-disk.json", sectors[0], start_cck=0, after_reads=0)
            assert page.title() == APPLICATION_TITLE
            check_player_controls(wasm.value.body())
            assert GAME_TITLE.encode() in wasm.value.body()
            check_same_game_overlap(context, page, url, errors)
            quick, quick_message = check_packaged_quick_restore(page, rom, first, second, output)
            row, saved = wait_for_progress(page, "quick", quick["saved_cck"])
            assert row["bases"] == {}, row["bases"]
            check_empty_drive(saved)
            ordinary_first, auto, ordinary_second = check_ordinary_and_autosave(page, sectors, output, quick_message)
            first_slot, first_save = ordinary_first
            second_slot, second_save = ordinary_second
            check_failed_autosave(page, auto, quick_message, output)
            check_failed_quick_overwrite(page, row, observe_owner(page)["snapshot"])
            assert_single_worker(page, errors)
            close_cck = saved["state"]["cck"]

        context = persistent_player_context(chromium, executable, profile, visible=visible)
        with observed_context(context, output, "progress-restart-failure.png"):
            page = start_page(context, url, errors)
            persisted, document = wait_for_progress(page, "quick", close_cck)
            assert persisted == row
            assert len(ordinary_slots(page)) == 2
            assert browser_record(page, "progress", [GAME_ID, "auto"]) == auto
            check_restored_state(document, saved)
            unopened = observe_owner(page)
            assert not unopened["running"]
            page.screenshot(path=str(output / "game-and-saves-after-restart.png"))
            load_library_quick(page)
            wait_generation(page, unopened["generation"] + 1)
            restored = check_quick_restore_boundary(page, saved, unopened["generation"] + 1,
                                                    output / "quick-restored-after-restart.json")
            check_empty_drive(restored)
            click(page, "Game & saves")
            wait_gameplay_input(page, False)
            # The catalog is in IndexedDB key order: auto, quick, then the two
            # ordinary entries. Their generated IDs decide only their row order.
            row_y = dict(zip(sorted((first_slot, second_slot)), (138, 161), strict=True))
            load_restarted_disk_progress(page, (120, row_y[first_slot]), first_save,
                                         "first", sectors[0], output / "ordinary-first-restored.json")
            click(page, "Game & saves")
            wait_gameplay_input(page, False)
            before_delete = observe_owner(page)
            click(page, (167, row_y[first_slot]))
            for _ in range(60):
                if ordinary_slots(page) == {second_slot}:
                    break
                page.wait_for_timeout(200)
            else:
                raise AssertionError("Deleting an ordinary save did not leave exactly the other entry")
            after_delete = observe_owner(page)
            assert after_delete["generation"] == before_delete["generation"]
            assert not before_delete["running"] and not after_delete["running"]
            check_restored_state(after_delete["snapshot"], before_delete["snapshot"])
            assert_single_worker(page, errors)

        context = persistent_player_context(chromium, executable, profile, visible=visible)
        with observed_context(context, output, "progress-delete-restart-failure.png"):
            page = start_page(context, url, errors)
            assert ordinary_slots(page) == {second_slot}
            assert browser_record(page, "progress", [GAME_ID, second_slot]) == second_save
            assert browser_record(page, "progress", [GAME_ID, "quick"]) == row
            assert browser_record(page, "progress", [GAME_ID, "auto"]) == auto
            assert not observe_owner(page)["running"]
            page.screenshot(path=str(output / "game-and-saves-after-delete.png"))
            load_restarted_disk_progress(page, (120, 138), second_save,
                                         "third", sectors[2], output / "ordinary-second-restored.json")
            click(page, "Game & saves")
            wait_gameplay_input(page, False)
            load_restarted_disk_progress(page, (148, 92), auto,
                                         "second", sectors[1], output / "auto-restored.json")
            click(page, "Game & saves")
            wait_gameplay_input(page, False)
            quick_generation = observe_owner(page)["generation"] + 1
            load_library_quick(page)
            wait_generation(page, quick_generation)
            check_empty_drive(check_quick_restore_boundary(
                page, saved, quick_generation, output / "quick-restored-after-delete.json",
            ))
            assert_single_worker(page, errors)
    prepared = check_prepared_start(chromium, executable, output, game, saved, visible=visible)
    return {"restored_quick_cck": close_cck, "game": GAME_TITLE, "prepared_start_loaded": prepared,
            "ordinary_saves_restored": 2, "autosave_restored": True, "ordinary_deletion_persisted": True}


def run(browser_executable, output, *, visible=True, write_back_only=False):
    with sync_playwright() as playwright:
        chromium = playwright.chromium
        result = {"disk_write_back": check_browser_disk_write_back(
            chromium, browser_executable, output / "write-back", visible=visible,
        )}
        if not write_back_only:
            from test_disk_patrol_in_browser import check_production_demo

            result["demo"] = check_production_demo(
                chromium, browser_executable, output / "demo", visible=visible,
            )
            result["progress_restart"] = check_progress_restart(
                chromium, browser_executable, output / "progress", visible=visible,
            )
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--browser-executable")
    parser.add_argument("--output", type=Path, default=Path(".agent/tmp/browser-player"))
    parser.add_argument("--write-back-only", action="store_true", help="Run only the disk recording cases")
    args = parser.parse_args()
    if not __debug__:
        parser.error("The browser Player workflow requires Python assertions")
    args.output.mkdir(parents=True, exist_ok=True)
    directory = Path(mkdtemp(prefix="play-", dir=args.output))
    result = run(args.browser_executable, directory, write_back_only=args.write_back_only)
    report = json.dumps(result, indent=2)
    (args.output / "result.json").write_text(report, encoding="utf-8")
    print(report)


if __name__ == "__main__":
    main()

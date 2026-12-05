"""Exercise manual WASM setup, file save/import and disk swaps in Chromium.

Build with python tools/web.py build, then provide local ROM/ADF files and an
installed Chromium executable. The test serves only the built distribution
on loopback.
File selection exercises the HTML input fallback and the picker adapter.
The write-back regression supplies real external file handles through that
adapter and checks Chromium's permissions and the operating system file.

The media case exports a paused browser state and generated inputs into the
output's media directory. The milestone profile runs the full exchange.
Supply --native-state to diagnose the return trip with an existing unchanged
native re-export and its adjacent browser save and media fixtures.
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
from tempfile import TemporaryDirectory
from urllib.parse import urlparse
from zipfile import ZIP_DEFLATED, ZipFile

from playwright.sync_api import sync_playwright

from browser_test_server import serve_distribution
from browser_test_support import (
    VIEWPORT_DEVICE_SCALE_FACTOR, chromium_options, fixed_viewport_launch_options, observed_context,
)


# eframe renders these controls into one canvas without individual browser
# accessibility nodes. Use visible control targets in the one-to-one canvas at 100% zoom.
VIEWPORT = {"width": 1280, "height": 800}
APPLICATION_TITLE = "Amiga 500 Developer Studio"
CONTROL_POINTS = {
    "Setup Kickstart": (106, 108),
    "Setup first Kickstart": (106, 158),
    # The first ROM's recognition and support labels wrap above this option.
    "Setup replacement Kickstart": (130, 227),
    "Configuration Kickstart": (106, 316),
    "Configuration first Kickstart": (106, 366),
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
    "Export state": (1119, 355),
    "Import state": (1119, 379),
    "Studio Step Line": (540, 17),
    "Studio Game View": (808, 17),
    "Game Manual setup": (47, 17),
    "Game Help": (111, 17),
    "Game Close Help": (793, 47),
    "Configurations Help": (610, 12),
    "Configurations Close Help": (1012, 37),
    "Studio Help": (875, 17),
    "Studio Close Help": (32, 599),
    "Configurations": (161, 12),
    "Configuration Name": (148, 149),
    "Configuration Cancel": (86, 788),
    "Pause / Resume binding": (122, 600),
    "Amiga port 2 device": (58, 462),
    "Amiga port 2 Disconnected": (62, 489),
    "Configuration Save": (29, 788),
    "Return to session": (278, 12),
    "DF0 dropdown": (1154, 79),
    "DF0 Eject / Empty": (1154, 105),
    "DF0 first disk": (1154, 128),
    "DF0 second disk": (1154, 151),
    "DF0 Read only": (1154, 102),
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
    """Decode the real download independently of the Rust or Wasm codec."""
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


def check_source(snapshot, rom, disk, mounted_id=None):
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
    for drive in drives[1:]:
        assert not drive["connected"] and not drive["disk_inserted"] and drive["track_data"] is None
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
        window.workerReport = {outputs:0, wakes:0, failures:[]};
        window.Worker = class extends OriginalWorker {
            constructor(url, options) {
                super(url, options);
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
    x, y = CONTROL_POINTS[control]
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


def export_state(page, path, *, via_shortcut=False):
    with page.expect_download(timeout=30000) as download:
        if via_shortcut:
            page.keyboard.press("Control+s")
        else:
            click(page, "Export state")
    download.value.save_as(path)
    return json.loads(path.read_text(encoding="utf-8"))


def wait_generation(page, generation):
    page.wait_for_function("generation => globalThis.observedGeneration === generation",
                           arg=generation, timeout=30000)


def wait_gameplay_input(page, enabled):
    page.wait_for_function("enabled => window.observedInput?.gamepads === enabled",
                           arg=enabled, timeout=30000)


def wait_for_gui_draw(page):
    page.evaluate("() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))")


def wait_for_worker_output(page, action):
    outputs = page.evaluate("workerReport.outputs")
    action()
    page.wait_for_function("outputs => workerReport.outputs > outputs", arg=outputs, timeout=30000)
    wait_for_gui_draw(page)


def import_state(page, path, generation):
    select_file(page, "Import state", path)
    wait_generation(page, generation)
    page.wait_for_timeout(300)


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


def check_remount(page, snapshot, rom, disk, replacement, generation, output):
    mounted_id = check_source(snapshot, rom, disk)
    mounted_label = drive_label(page)
    replacement_label = select_disk(page, "DF0 first disk", "the replacement disk")
    before = export_state(page, output / "before-modified-track-rejection.json")
    replacement_id = check_source(before, rom, replacement)
    assert replacement_id != mounted_id
    assert page.evaluate("observedGeneration") == generation

    # The previous save targets the other disk. Add an obsolete field to its
    # otherwise valid disk reference.
    malformed = deepcopy(snapshot)
    altered_track = bytes([0xAA]) * 12_484 + bytes.fromhex("deadbeef") * 4
    disk_reference(malformed)["modified_tracks"] = {"0": b64encode(altered_track).decode("ascii")}
    fixture = output / "modified-track-fixture.json"
    fixture.write_text(json.dumps(malformed, separators=(",", ":")), encoding="utf-8")
    error = reject_import(page, fixture, "unknown field `modified_tracks`", output / "modified-track-rejected.png")
    assert page.evaluate("observedGeneration") == generation
    assert drive_label(page) == replacement_label
    after = export_state(page, output / "after-modified-track-rejection.json")
    check_restored_state(after, before)
    assert after["header"]["association"] == before["header"]["association"]

    empty_label = select_disk(page, "DF0 Eject / Empty", "ejection")
    assert len({mounted_label, replacement_label, empty_label}) == 3
    assert select_disk(page, "DF0 second disk", "reinsertion") == mounted_label
    assert page.evaluate("observedGeneration") == generation, "Disk swap replaced the machine"
    remounted = export_state(page, output / "remounted.json")
    check_source(remounted, rom, disk, mounted_id)
    assert remounted["state"]["cck"] == snapshot["state"]["cck"]
    return {"rejected_track_map": error, "cck": before["state"]["cck"], "generation": generation,
            "replacement_drive_id": replacement_id, "remounted_drive_id": mounted_id}


def check_offline_help(context, page, view, generation, output, panel):
    """Check the Close control and scrollable body on the offline canvas."""
    label = f"{view} Help"
    close_label = f"{view} Close Help"
    help_x, help_y = CONTROL_POINTS[label]
    toggle = {"x": help_x - 8, "y": help_y - 8, "width": 16, "height": 16}
    close_x, close_y = CONTROL_POINTS[close_label]
    close = {"x": close_x - 20, "y": close_y - 8, "width": 40, "height": 16}
    stem = f"{view.lower()}-help"
    context.set_offline(True)
    try:
        page.mouse.move(0, 0)
        closed = page.screenshot(clip=panel)
        closed_header = page.screenshot(clip=close)
        inactive_toggle = page.screenshot(clip=toggle)
        click(page, label)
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
            click(page, close_label)
            page.mouse.move(0, 0)
            page.wait_for_timeout(300)
            assert page.screenshot(clip=toggle) == inactive_toggle, f"{view} Help is still marked open"
            header_after_close = page.screenshot(clip=close)
            assert header_after_close != open_header, f"{view} Close is still visible"
            # Studio's bottom panel changes the dock heights and the rows they show.
            if view != "Studio":
                assert page.screenshot(clip=panel) == closed, f"{view} Help did not close"
                assert header_after_close == closed_header, f"{view} content did not fill the Help header"

        close_guide()
        page.screenshot(path=str(output / f"{stem}-closed.png"))
        click(page, label)
        page.mouse.move(0, 0)
        page.wait_for_timeout(300)
        assert page.screenshot(clip=panel) == initial, f"{view} Help did not reopen at the beginning"
        assert page.screenshot(clip=close) == open_header, f"{view} Help reopened without Close"
        assert page.screenshot(clip=toggle) == active_toggle, f"{view} Help reopened without being marked open"
        close_guide()
        assert page.evaluate("observedGeneration") == generation
    finally:
        context.set_offline(False)


def check_workflow(browser, url, rom, disk, output):
    context = player_context(browser)
    page = context.new_page()
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    press = partial(click, page)
    save = partial(export_state, page)
    load = partial(import_state, page)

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
        # The canvas toolbar exposes no DOM or AccessKit nodes. Check the loaded
        # Wasm for a shared control and the native button's application-specific ID.
        application = wasm.value.body()
        assert b"Step Frame" in application
        assert b"Debug View" not in application
        for title in (b"Game View player guide", b"Developer Studio guide", b"Configurations guide"):
            assert title in application, f"Guide missing from the browser Wasm: {title!r}"
        assert b"Game Library guide" not in application
        for retired in (
            b"Load Binary from File", b"Load Binary into Memory",
            b"Recent binaries", b"Load ROM from File",
            b"Replace current session?", b"Replace session", b"Keep current session",
        ):
            assert retired not in application, f"Retired application control found in Wasm: {retired!r}"
        assert b"Add Kickstart" in application
        assert b"amiga-game-screenshot-button" not in application, (
            "Native screenshot button ID found in browser Wasm"
        )
        assert b"amiga-game-cover-button" not in application, (
            "Native cover button ID found in browser Wasm"
        )
        stage = "save export"
        saved_path = output / "exported.json"
        saved = save(saved_path)
        check_standard_encoding(page, saved)
        saved_id = check_source(saved, rom, disk)
        assert saved["state"]["cck"] > 0
        stage = "state import"
        page.evaluate("document.title = 'Before state restore'")
        load(saved_path, 3)
        assert page.title() == APPLICATION_TITLE
        restored = save(output / "restored.json")
        check_restored_state(restored, saved)
        check_source(restored, rom, disk, saved_id)
        page.screenshot(path=str(output / "restored.png"))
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
        assert page.evaluate("observedGeneration") == 3
        after_retired_inputs = save(output / "after-retired-inputs.json")
        assert after_retired_inputs["state"] == restored["state"], "Retired program inputs changed the machine"
        stage = "offline Game help"
        check_offline_help(context, page, "Game", 3, output,
                           {"x": 768, "y": 70, "width": 280, "height": 475})
        after_help = save(output / "after-help.json")
        assert after_help["state"] == restored["state"], "Reading Help changed the paused machine"
        stage = "offline Studio help"
        wait_for_worker_output(page, lambda: page.keyboard.press("F12"))
        page.wait_for_timeout(300)
        check_offline_help(context, page, "Studio", 3, output,
                           {"x": 8, "y": 620, "width": 585, "height": 165})
        wait_for_worker_output(page, lambda: press("Studio Game View"))
        page.wait_for_timeout(300)
        stage = "configuration Cancel"
        stored_before_edit = page.evaluate("localStorage.getItem('player_configurations')")
        press("Game Manual setup")  # The existing machine remains paused.
        page.wait_for_timeout(300)
        press("Configurations")
        page.wait_for_timeout(300)
        page.screenshot(path=str(output / "configuration.png"))
        stage = "offline Configurations help"
        check_offline_help(context, page, "Configurations", 3, output,
                           {"x": 988, "y": 59, "width": 275, "height": 390})
        stage = "configuration Cancel"
        press("Configuration Name")
        page.keyboard.press("Control+a")
        page.keyboard.type("Cancelled edit")
        press("Configuration Cancel")
        page.wait_for_timeout(400)
        assert page.evaluate("localStorage.getItem('player_configurations')") == stored_before_edit
        assert page.evaluate("observedGeneration") == 3, "Cancel changed the machine generation"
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
        page.wait_for_function("globalThis.observedGeneration === 4", timeout=30000)
        page.wait_for_timeout(300)
        press("Return to session")
        page.wait_for_timeout(300)
        changed = save(output / "changed-ports.json")
        expected = json.loads(json.dumps(saved["state"]))
        expected["game_ports"]["state"]["port2"] = "None"
        assert changed["state"] == expected, "Stopped controls save changed machine progress or receivers"
        stage = "load older endpoint types with current controls"
        load(saved_path, 5)
        current = save(output / "current-controls-load.json")
        assert current["state"] == expected, "Import restored historical attachments or changed progress"
        page.screenshot(path=str(output / "current-controls-load.png"))
        stage = "reject obsolete track data and remount the saved ADF"
        remount = check_remount(page, current, rom, disk, replacement, 5, output)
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
        generation = page.evaluate("observedGeneration")
        page.keyboard.press("F9")
        page.wait_for_timeout(300)
        assert page.evaluate("observedGeneration") == generation
        check_restored_state(save(output / "no-manual-quicksave.json"), advanced)

        saved_label = drive_label(page)
        press("Quick save")
        replacement_label = select_disk(page, "DF0 first disk", "replacement before quick load")
        assert replacement_label != saved_label
        generation = page.evaluate("observedGeneration")
        updates = page.evaluate("workerReport.outputs")
        page.keyboard.press("F9")
        wait_generation(page, generation + 1)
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
        assert page.evaluate("localStorage.getItem('player_configurations')") == stored
        press("Start")
        assert page.evaluate("observedGeneration") == 1, "Stored Kickstart selection started without file bytes"
        assert not errors, errors
        assert not page.evaluate("workerReport.failures")
        return {"browser": browser.version, "paused_notifications": counts,
                "saved_cck": saved["state"]["cck"], "restored_cck": restored["state"]["cck"],
                "current_ports": current["state"]["game_ports"]["state"]["port2"],
                "configuration_cancel": True, "stopped_configuration_save": True,
                "retired_program_inputs_ignored": True,
                "recorded_keyboard_shortcut": True,
                "shared_quicksave_buttons_and_shortcuts": True,
                "disk_remount": remount,
                "manual_setup_and_restore_title": APPLICATION_TITLE,
                "offline_help": ["Game", "Configurations", "Studio"],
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


def reject_import(page, saved_path, expected_text, screenshot):
    select_file(page, "Import state", saved_path)
    return read_file_error(page, expected_text, screenshot)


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


def check_rejected_imports(browser, url, rom, disk, saved_path, output):
    context = player_context(browser)
    errors = []
    page = start_page(context, url, errors)
    try:
        copy = {
            "name": "Unrelated copy.adf",
            "mimeType": "application/octet-stream",
            "buffer": disk.read_bytes(),
        }
        setup_files(page, rom, (copy,))
        click(page, "Return to session")
        before = export_state(page, output / "before-rejected-loads.json")
        assert before["header"]["association"]["mounted"] == [None] * 4
        missing = reject_import(page, saved_path, "is unavailable", output / "missing-adf.png")
        assert disk.name in missing and "DF0" in missing
        assert page.evaluate("observedGeneration") == 1
        after = export_state(page, output / "after-missing-adf.json")
        check_restored_state(after, before)
        assert after["header"]["association"] == before["header"]["association"]

        click(page, "Game Manual setup")
        select_file(page, "Select disk", {
            "name": disk.name,
            "mimeType": "application/octet-stream",
            "buffer": bytes([0xEE]) * (880 * 1024),
        })
        page.wait_for_timeout(400)
        for selection in (disk, copy):
            select_file(page, "Select disk", selection)
            page.wait_for_timeout(400)
        click(page, "Return to session")
        ambiguous = reject_import(page, saved_path, "is ambiguous", output / "ambiguous-adf.png")
        assert disk.name in ambiguous and "DF0" in ambiguous
        after = export_state(page, output / "after-ambiguous-adf.json")
        check_restored_state(after, before)
        assert after["header"]["association"] == before["header"]["association"]

        previous = json.loads(saved_path.read_text(encoding="utf-8"))
        drive = previous["state"]["floppy"]["drives"][0]
        drive["track_data"] = {"name": "missing-old-media.adf", "sha256": "invalid"}
        previous_path = output / "obsolete-disk-reference.json"
        previous_path.write_text(json.dumps(previous), encoding="utf-8")
        incompatible = reject_import(
            page, previous_path, "unknown field `name`", output / "obsolete-disk-reference.png",
        )
        assert page.evaluate("observedGeneration") == 1
        after = export_state(page, output / "after-obsolete-disk-reference.json")
        check_restored_state(after, before)
        assert after["header"]["association"] == before["header"]["association"]
        assert not errors and not page.evaluate("workerReport.failures"), errors
        return {"missing_adf": missing, "ambiguous_adf": ambiguous, "obsolete_disk_reference": incompatible,
                "cck": before["state"]["cck"], "generation": 1}
    finally:
        context.close()


def check_fresh_restore(browser, url, rom, first, second, saved_path, output, *, edited_d7=None):
    context = player_context(browser)
    errors = []
    page = start_page(context, url, errors)
    try:
        expected = json.loads(saved_path.read_text(encoding="utf-8"))
        assert Path(disk_reference(expected)["locator"]).name == second.name
        disk_reference(expected)["locator"] = second.name
        setup_files(page, rom, (second, first))
        # First is currently selected in setup. Load must restore second
        # under its new page-local ID, without choosing Start.
        click(page, "Return to session")
        assert page.evaluate("observedGeneration") == 1
        import_state(page, saved_path, 2)
        restored = export_state(page, output / "fresh-restored.json")
        check_standard_encoding(page, restored)
        check_restored_state(restored, expected)
        if edited_d7 is not None:
            assert restored["state"]["cpu"]["d"][7] == edited_d7, "The restore lost the native D7 edit"
        restored_id = check_source(restored, rom, second)
        assert restored_id != expected["header"]["association"]["mounted"][0]
        current_sector = second.read_bytes()[:512]
        page.keyboard.press("F5")
        after_read = checked_guest_read(
            page, output / "fresh-guest-read.json", current_sector,
            after_reads=guest_completed_reads(restored),
        )
        check_source(after_read, rom, second, restored_id)
        if edited_d7 is not None:
            assert after_read["state"]["cpu"]["d"][7] == edited_d7, "The guest read changed D7"

        restored_label = drive_label(page)
        swapped_label = select_disk(page, "DF0 second disk", "the first ADF")
        swapped = export_state(page, output / "fresh-swapped.json")
        swapped_id = check_source(swapped, rom, first)
        assert swapped_id != restored_id
        empty_label = select_disk(page, "DF0 Eject / Empty", "ejection")
        assert len({restored_label, swapped_label, empty_label}) == 3
        empty = export_state(page, output / "fresh-ejected.json")
        check_empty_drive(empty)
        assert select_disk(page, "DF0 first disk", "the restored ADF") == restored_label
        reinserted = export_state(page, output / "fresh-reinserted.json")
        check_source(reinserted, rom, second, restored_id)
        for snapshot in (swapped, empty, reinserted):
            assert snapshot["state"]["cck"] == after_read["state"]["cck"]
        assert page.evaluate("observedGeneration") == 2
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
        assert page.evaluate("observedGeneration") == 2, "Removal changed the current machine"
        # Manual setup needs supplied ROM bytes before it can start a new machine.
        click(page, "Return to session")
        after_removal = export_state(page, output / "fresh-kickstart-removed.json")
        check_restored_state(after_removal, reinserted)
        assert after_removal["header"]["association"] == reinserted["header"]["association"]
        assert sha256(rom.read_bytes()).hexdigest() == restored["state"]["physical_memory"]["kickstart_rom"]["sha256"]
        assert not errors and not page.evaluate("workerReport.failures"), errors
        return {"cck": restored["state"]["cck"], "generation": 2,
                "restored_drive_id": restored_id, "swapped_drive_id": swapped_id,
                "ejected": True, "reinserted_drive_id": restored_id,
                "page_kickstart_removed": True}
    except Exception:
        page.screenshot(path=str(output / "fresh-restore-failure.png"))
        raise
    finally:
        context.close()


def check_media_restore(browser, url, output):
    output.mkdir(parents=True, exist_ok=True)
    rom, replacement_rom, first, second = create_media_fixtures(output)
    original_digests = {
        path: sha256(path.read_bytes()).digest() for path in (rom, replacement_rom, first, second)
    }
    saved_path = output / "browser.json"
    context = player_context(browser)
    errors = []
    page = start_page(context, url, errors)
    try:
        setup_files(page, rom, (first, second))
        click(page, "Start")
        wait_generation(page, 2)
        saved = checked_guest_read(page, saved_path, second.read_bytes()[:512])
        check_standard_encoding(page, saved)
        saved_id = check_source(saved, rom, second)
        assert saved["state"]["cck"] > 0
        assert saved["state"]["cpu"]["d"][0] == 0x2A
        frame = decode_base64(saved["state"]["denise"]["frame_builder"]["buffer"])
        assert pack("<I", 0xFF1199EE) in frame
        check_restored_state(export_state(page, output / "browser-still-paused.json"), saved)

        saved_label = drive_label(page)
        click(page, "Quick save")
        select_disk(page, "DF0 first disk", "the replacement ADF")
        page.keyboard.press("F5")
        swapped = checked_guest_read(page, output / "manual-byte-only-swapped.json", first.read_bytes()[:512])
        swapped_id = check_source(swapped, rom, first)
        assert swapped_id != saved_id
        page.keyboard.press("F9")
        generation = 3
        wait_generation(page, generation)
        loaded = checked_guest_read(
            page, output / "manual-byte-only-restored.json", second.read_bytes()[:512],
            after_reads=guest_completed_reads(saved),
        )
        check_source(loaded, rom, second, saved_id)
        assert loaded["state"]["floppy"]["drives"][0]["write_protected"]
        assert loaded["header"]["read_only"] == [True] * 4
        assert loaded["state"]["cck"] > saved["state"]["cck"]
        assert drive_label(page) == saved_label
        assert page.evaluate("observedGeneration") == generation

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
        replacement = export_state(page, output / "browser-manual-replacement.json")
        assert page.evaluate("observedGeneration") == generation
        assert replacement["state"]["cck"] > 0
        assert replacement["state"]["cpu"]["d"][0] == 0x53
        check_source(replacement, replacement_rom, first)
        page.keyboard.press("F9")
        page.wait_for_timeout(300)
        assert page.evaluate("observedGeneration") == generation, "A new launch retained its previous quicksave"
        after_quick_load = export_state(page, output / "browser-new-launch-no-quicksave.json")
        check_restored_state(after_quick_load, replacement)
        assert after_quick_load["header"]["association"] == replacement["header"]["association"]
        assert not errors and not page.evaluate("workerReport.failures"), errors
    except Exception:
        page.screenshot(path=str(output / "paused-export-failure.png"))
        raise
    finally:
        context.close()

    result = check_rejected_imports(browser, url, rom, second, saved_path, output)
    result["manual_replacement_generation"] = generation
    current_path = output / "current" / second.name
    current_path.parent.mkdir(exist_ok=True)
    current_bytes = bytes([0x6d]) * 512 + second.read_bytes()[512:]
    current_path.write_bytes(current_bytes)
    result["fresh_page"] = check_fresh_restore(browser, url, rom, first, current_path, saved_path, output)
    assert current_path.read_bytes() == current_bytes
    for path, digest in original_digests.items():
        assert sha256(path.read_bytes()).digest() == digest, f"Media changed at {path}"
    return result


def check_native_export(native_path, *, edited_d7=None):
    original = native_path.with_name("browser.json")
    rom, first, second = (native_path.with_name(name) for name in ("test.rom", "first.adf", "second.adf"))
    browser_save = json.loads(original.read_text(encoding="utf-8"))
    native_save = json.loads(native_path.read_text(encoding="utf-8"))
    assert "version" not in native_save["header"]
    native_locator = Path(disk_reference(native_save)["locator"])
    assert native_locator.is_absolute() and native_locator.resolve() == second.resolve()
    comparable = deepcopy(native_save)
    disk_reference(comparable)["locator"] = second.name
    browser_id = check_source(browser_save, rom, second)
    if edited_d7 is not None:
        assert browser_save["state"]["cpu"]["d"][7] != edited_d7, "The D7 edit must change the state"
        browser_save["state"]["cpu"]["d"][7] = edited_d7
    check_restored_state(comparable, browser_save)
    native_id = check_source(comparable, rom, second)
    assert native_id != browser_id
    return rom, first, second


def check_native_exchange(browser, url, native_path, output, *, edited_d7=None):
    rom, first, second = check_native_export(native_path, edited_d7=edited_d7)
    return check_fresh_restore(
        browser, url, rom, first, second, native_path, output, edited_d7=edited_d7,
    )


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


def disk_recording_rom(payload=None):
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
        state = export_state(page, output)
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


def persistent_player_context(chromium, executable, profile, write_guard, *, launch_options=None):
    preferences = Path(profile) / "Default" / "Preferences"
    preferences.parent.mkdir()
    preferences.write_text(json.dumps({
        "profile": {"default_content_setting_values": {"file_system_write_guard": write_guard}},
    }), encoding="utf-8")
    options = (chromium_options(chromium, executable) if launch_options is None else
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
    # The restored checkbox can be rechecked. The wrapped DF0 label below
    # Import state still explains why the disk is effectively protected.
    # Drag from its first character through the last possible line.
    page.evaluate("globalThis.copiedText = ''")
    page.mouse.move(1103, 400)
    page.mouse.down()
    wait_for_gui_draw(page)
    page.mouse.move(1268, 431, steps=12)
    page.mouse.up()
    wait_for_gui_draw(page)
    page.keyboard.press("Control+c")
    page.wait_for_function("globalThis.copiedText.length > 0", timeout=5000)
    text = page.evaluate("globalThis.copiedText")
    assert " ".join(text.split()) == reason, text


def check_browser_disk_write_back(chromium, executable, url, output):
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
        case = output / permission
        case.mkdir(exist_ok=True)
        disk = case / "recording.adf"
        disk.write_bytes(original)
        with TemporaryDirectory(prefix="chrome-", dir=case) as profile:
            context = persistent_player_context(chromium, executable, profile, chrome_setting)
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
                pause_at_guest_write_trigger(page, case / "before-protected-recording.json")
                resume_guest_for_recording(page)
                protected = checked_guest_recording(page, case / "protected.json", source_sector, True)
                disk_id = check_source(protected, rom, disk)
                assert disk.read_bytes() == original, "Protected recording changed the external file"

                if permission == "granted":
                    before_unlock = page.evaluate("testAdfIo.events.length")
                click(page, "DF0 Read only")
                if permission in ("granted", "extended"):
                    toggled = export_state(page, case / "toggle.json")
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
                        check_switch_during_pending_write(page, case, rom, disk, disk_id, original, expected)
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
                    toggled = export_state(page, case / "toggle.json")
                    check_restored_state(toggled, protected)
                    assert toggled["header"]["read_only"] == [True] * 4
                    assert disk.read_bytes() == original
                    writable_save = output / "granted" / "writable.json"
                    import_state(page, writable_save, 3)
                    denied = export_state(page, case / "restored-writable-request.json")
                    check_source(denied, rom, disk, disk_id)
                    assert denied["header"]["read_only"] == [False, True, True, True]
                    assert denied["state"]["floppy"]["drives"][0]["write_protected"]
                    assert disk.read_bytes() == original
                    check_restored_write_protection_reason(page, permission)
                    import_state(page, output / "granted" / "before-writable-recording.json", 4)
                    page.keyboard.press("F6")
                    click(page, "Quick load")
                    wait_generation(page, 5)
                    pause_at_guest_write_trigger(page, case / "before-denied-recording.json")
                    resume_guest_for_recording(page)
                    attempted = checked_guest_recording(
                        page, case / "attempted-recording.json", source_sector, False, protected=True,
                    )
                    check_source(attempted, rom, disk, disk_id)
                    assert page.evaluate("observedGeneration") == 5
                    assert disk.read_bytes() == original, "Denied guest write changed the external file"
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


def check_switch_during_pending_write(page, output, rom, disk, disk_id, original, expected):
    page.wait_for_function("typeof testAdfIo.closeFile === 'function'", timeout=30000)
    pending = [["read", disk.name], ["closing", disk.name]]
    assert page.evaluate("testAdfIo.events") == pending
    before_switch = export_state(page, output / "before-pending-write-switch.json", via_shortcut=True)

    page.keyboard.press("F12")
    wait_gameplay_input(page, False)
    held = export_state(page, output / "switch-with-pending-write.json", via_shortcut=True)
    assert held["state"]["cck"] == before_switch["state"]["cck"], "Clock advanced during the held file write"
    assert page.evaluate("observedGeneration") == 3
    assert page.evaluate("testAdfIo.events") == pending
    assert disk.read_bytes() == original, "The view change committed the delayed write"
    check_source(held, rom, disk, disk_id)

    page.evaluate("testAdfIo.closeFile()")
    committed = pending + [["committed", disk.name]]
    page.wait_for_function("expected => JSON.stringify(testAdfIo.events) === JSON.stringify(expected)",
                           arg=committed, timeout=30000)
    # The owner can now finish the field and acknowledge the Studio request.
    for _ in range(4):
        studio = export_state(page, output / "studio-after-committed-write.json", via_shortcut=True)
        if studio["state"]["denise"]["frame_cursor"]["field_finished"]:
            break
        page.wait_for_timeout(200)
    else:
        raise AssertionError("Studio did not pause at a completed field after the write acknowledgement")
    page.keyboard.press("F11")
    stepped = export_state(page, output / "studio-stepped-write.json", via_shortcut=True)
    assert stepped["state"]["cck"] == studio["state"]["cck"] + 1, "Studio did not step the original machine"
    wait_for_worker_output(page, lambda: page.keyboard.press("F12"))
    returned = export_state(page, output / "game-after-committed-write.json")
    assert returned["state"] == stepped["state"], "Returning to Game changed the paused machine"
    check_source(returned, rom, disk, disk_id)
    assert returned["header"]["read_only"] == [False, True, True, True]
    assert not returned["state"]["floppy"]["drives"][0]["write_protected"]
    assert page.evaluate("observedGeneration") == 3
    assert page.evaluate("testAdfIo.events") == committed
    assert disk.read_bytes() == expected, "Chromium committed unexpected ADF bytes"


def check_manual_restore_with_handles(chromium, executable, url, output):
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
        context = persistent_player_context(chromium, executable, profile, 1)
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
            saved = export_state(page, output / "saved-slot.json")
            saved_id = check_source(saved, rom, saved_disk)
            assert saved["header"]["read_only"] == [False, True, True, True]
            assert not saved["state"]["floppy"]["drives"][0]["write_protected"]
            saved_label = drive_label(page)
            click(page, "Quick save")
            wait_for_worker_output(page, lambda: page.keyboard.press("F12"))
            page.keyboard.press("F11")
            stepped = export_state(page, output / "studio-after-quick-save.json", via_shortcut=True)
            assert stepped["state"]["cck"] == saved["state"]["cck"] + 1
            wait_for_worker_output(page, lambda: page.keyboard.press("F12"))
            returned = export_state(page, output / "game-after-quick-save.json")
            assert returned["state"] == stepped["state"], "A view change altered the paused machine"
            check_source(returned, rom, saved_disk, saved_id)
            assert page.evaluate("observedGeneration") == 2
            live_label = select_disk(page, "DF0 first disk", "the live disk B", previous_label=saved_label)
            assert live_label != saved_label
            live_label_mask = drive_label_mask(page, live_label)
            assert live_label_mask != drive_label_mask(page, saved_label)
            live = export_state(page, output / "live-before-failed-restore.json")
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
                after_failure = export_state(page, output / "live-after-failed-restore.json")
                check_restored_state(after_failure, live)
                check_source(after_failure, rom, live_disk, live_id)
                assert live_disk.read_bytes() == live_bytes
                assert missing.read_bytes() == saved_bytes
            finally:
                missing.rename(saved_disk)

            with saved_disk.open("r+b") as file:
                file.write(edited_sector)
            click(page, "DF0 Read only")
            unlocked = export_state(page, output / "live-before-recording.json")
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

            restored = pause_at_guest_write_trigger(page, output / "restored-slot.json")
            check_source(restored, rom, saved_disk, saved_id)
            assert restored["state"]["cck"] > saved["state"]["cck"]
            assert restored["header"]["read_only"] == [False, True, True, True]
            assert restored["state"]["floppy"]["drives"][0]["write_protected"]
            assert drive_label(page) == saved_label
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
                    "game_return_cck": returned["state"]["cck"],
                    "guest_sector": sha256(guest_dma_sector(readback)).hexdigest()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--browser-executable", required=True)
    parser.add_argument("--rom", type=Path)
    parser.add_argument("--disk", type=Path)
    parser.add_argument("--dist", type=Path, default=Path(".agent/tmp/web-dist"))
    parser.add_argument("--output", type=Path, default=Path(".agent/tmp/browser-player"))
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--native-state", type=Path,
                           help="Unchanged native re-export of media/browser.json with adjacent fixtures")
    selection.add_argument("--write-back-only", action="store_true",
                           help="Run only the browser ADF write-back and handle restoration regressions")
    args = parser.parse_args()
    if not __debug__:
        parser.error("The browser player workflow requires Python assertions")
    full_workflow = not (args.native_state or args.write_back_only)
    if full_workflow and (args.rom is None or args.disk is None):
        parser.error("--rom and --disk are required for the full workflow")
    args.output.mkdir(parents=True, exist_ok=True)
    with serve_distribution(args.dist) as url, sync_playwright() as playwright:
        result = {}
        if not args.write_back_only:
            browser = playwright.chromium.launch(
                **chromium_options(playwright.chromium, args.browser_executable),
            )
            try:
                if args.native_state:
                    result["native_exchange"] = check_native_exchange(
                        browser, url, args.native_state, args.output,
                    )
                else:
                    result = check_workflow(browser, url, args.rom, args.disk, args.output)
                    result["archive_guest_sector_digests"] = check_archive_imports(browser, url, args.output)
                    result["media_restore"] = check_media_restore(browser, url, args.output / "media")
            finally:
                browser.close()
        if full_workflow or args.write_back_only:
            result["disk_write_back"] = check_browser_disk_write_back(
                playwright.chromium, args.browser_executable, url, args.output / "write-back",
            )
            result["manual_restore_with_handles"] = check_manual_restore_with_handles(
                playwright.chromium, args.browser_executable, url, args.output / "manual-restore",
            )
        (args.output / "result.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()

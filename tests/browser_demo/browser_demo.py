"""Observe the default demo through the production canvas in Chromium."""

from base64 import b64encode
from pathlib import Path
from shutil import copytree

from browser_support import build_browser_distribution, chromium_options
from browser_test_server import serve_distribution

ROOT = Path(__file__).resolve().parents[2]
DEMO_LIBRARY = ROOT / "examples/disk-patrol"
DEMO_TILE_COLORS = [0x224488, 0x3366AA, 0x4477CC]


def observe_canvas(page):
    canvas = page.locator("#amiga_canvas")
    encoded = b64encode(canvas.screenshot()).decode("ascii")
    return page.evaluate("""async encoded => {
        const bytes = Uint8Array.from(atob(encoded), character => character.charCodeAt(0));
        const bitmap = await createImageBitmap(new Blob([bytes], {type:'image/png'}));
        const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
        const context = canvas.getContext('2d');
        context.drawImage(bitmap, 0, 0);
        bitmap.close();
        const {width, height} = canvas;
        if (width !== 1280 || height !== 800) throw new Error('Unexpected demo canvas geometry');
        const data = context.getImageData(0, 0, width, height).data;
        const pixel = (x, y) => {
            const offset = (y * width + x) * 4;
            return (data[offset] << 16) | (data[offset + 1] << 8) | data[offset + 2];
        };
        // Sample inside tiles to exclude the antialiased edges at Fit scale.
        const firstCells = [235, 275, 320].map(x => pixel(x, 200));
        // The left margin stays clear of the board and sprites at Fit scale.
        // The lower point is inside the visible raster below line 300.
        const background = pixel(190, 200);
        const lowerBackground = pixel(190, 775);
        const ship = [];
        const bright = [];
        for (let y = 176; y < 607; y++) {
            for (let x = 211; x < 902; x++) {
                const color = pixel(x, y);
                if (color === 0xffcc55 || color === 0xdd6633) ship.push([x, y]);
                if (color === 0xffffdd) bright.push([x, y]);
            }
        }
        if (!ship.length) return {firstCells, background, lowerBackground};
        const shipX = Math.min(...ship.map(point => point[0]));
        const shipY = Math.min(...ship.map(point => point[1]));
        const shipBottom = Math.max(...ship.map(point => point[1]));
        const shot = bright.filter(([, y]) => y + 8 < shipY);
        return {firstCells, background, lowerBackground, shipX, shipY,
                exhaust:bright.filter(([, y]) => y >= shipBottom).length,
                shotY:shot.length ? Math.min(...shot.map(point => point[1])) : null};
    }""", encoded)


def observe_until(page, predicate, failure):
    for _ in range(60):
        row = observe_canvas(page)
        if predicate(row):
            return row
    raise AssertionError(failure)


def check_demo_controls(page, first):
    frames = [first]
    frames.extend(observe_canvas(page) for _ in range(50))
    splits = [(frame["background"], frame["lowerBackground"]) for frame in frames
              if frame["background"] != frame["lowerBackground"]]
    if splits:
        upper, lower = splits[0]
        raise AssertionError(f"The demo background split in {len(splits)} of {len(frames)} screenshots "
                             f"(first split: #{upper:06x} above, #{lower:06x} below)")
    background = {frame["background"] for frame in frames}
    exhaust = {frame["exhaust"] for frame in frames}
    assert len(background) > 1, "The demo background did not animate"
    assert len(exhaust) > 1, "The demo sprite's exhaust did not animate"

    page.locator("#amiga_canvas").click(position={"x": 400, "y": 280})
    for key, coordinate, sign in (("ArrowLeft", "shipX", -1), ("ArrowRight", "shipX", 1),
                                  ("ArrowUp", "shipY", -1), ("ArrowDown", "shipY", 1)):
        start = observe_canvas(page)[coordinate]
        page.keyboard.down(key)
        try:
            observe_until(page, lambda row: sign * (row.get(coordinate, start) - start) >= 3,
                          f"The demo sprite did not move for {key}")
        finally:
            page.keyboard.up(key)

    page.keyboard.down("Space")
    try:
        shot = observe_until(page, lambda row: row.get("shotY") is not None,
                             "Space did not fire a visible shot")
        observe_until(page, lambda row: row.get("shotY") is not None and row["shotY"] < shot["shotY"],
                      "The visible shot did not travel away from the sprite")
    finally:
        page.keyboard.up("Space")
    return {"background_samples": len(frames), "background_colors_observed": len(background),
            "sprite_frames_observed": len(exhaust)}


def check_production_demo(chromium, executable, output, *, visible=True, distribution=None):
    output.mkdir(parents=True, exist_ok=True)
    if distribution is None:
        distribution = output / "demo-dist"
        build_browser_distribution(distribution)
    library = output / "library"
    copytree(DEMO_LIBRARY, library)
    game = library / "Disk Patrol"
    disk = game / "disks/Disk Patrol.adf"
    modified = bytearray(disk.read_bytes())
    assert modified[:4] == bytes([1, 2, 3, 0])
    modified[0] = 3
    disk.write_bytes(modified)
    variant = output / "variant-dist"
    build_browser_distribution(variant, game=game)
    browser = chromium.launch(**chromium_options(chromium, executable, visible=visible))
    try:
        for site in (distribution, variant):
            with serve_distribution(site) as url:
                context = browser.new_context(viewport={"width":1280, "height":800}, device_scale_factor=1)
                try:
                    page = context.new_page()
                    page.goto(url)
                    page.bring_to_front()
                    if site == distribution:
                        first = observe_until(page, lambda row: "shipX" in row,
                                              "The production demo did not show its disk board and ship")
                        assert first["firstCells"] == DEMO_TILE_COLORS
                        observed = check_demo_controls(page, first)
                    else:
                        observe_until(page,
                                      lambda row: row["firstCells"] == [DEMO_TILE_COLORS[2], *DEMO_TILE_COLORS[1:]],
                                      "Changing one ADF cell did not change just that board color")
                    page.screenshot(path=str(output / ("demo.png" if site == distribution else "variant.png")))
                finally:
                    context.close()
    finally:
        browser.close()
    return {**observed, "first_cell_changed": True}

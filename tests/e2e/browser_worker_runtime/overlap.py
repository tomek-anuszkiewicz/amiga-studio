"""Verify same-game suspension through the packaged Player's Exchange queues."""

from time import monotonic

from browser_player_workflow import VIEWPORT, copy_label, wait_for_gui_draw
from browser_support import VIEWPORT_DEVICE_SCALE_FACTOR, observed_context


PAGE_OBSERVATION = """
(() => {
    let machineWorker;
    let sample;
    const report = window.overlapReport = {
        boots: [], wakes: 0, unexpected: [], admission: [], firstSlice: null, locks: 0,
    };
    // Keep an unrelated periodic UTC command out of the queue-fill fixture.
    const utc = Date.now();
    Date.now = () => utc;
    const NativeWorker = Worker;
    window.Worker = class extends NativeWorker {
        constructor(url, options) {
            super(url, options);
            if (!new URL(url, location.href).pathname.endsWith('/machine_worker.js')) return;
            machineWorker = this;
            this.addEventListener('message', ({data}) => {
                if (data.type === 'verification-overlap-state') sample(data.value);
                else if (data.type === 'verification-overlap-first-slice') report.firstSlice = data.value;
                else if (data.type !== 'output' && data.type !== 'stopped') report.unexpected.push(data.type);
            });
        }
        postMessage(message, ...transfer) {
            if (this === machineWorker) {
                if (message === null) report.wakes++;
                else if (message?.module) {
                    report.boots.push({
                        fields: Object.keys(message).sort(),
                        module: message.module instanceof WebAssembly.Module,
                        shared: message.memory?.buffer instanceof SharedArrayBuffer,
                    });
                } else if (message?.type !== 'verification-overlap-command') {
                    report.unexpected.push(message?.type ?? typeof message);
                }
            }
            return super.postMessage(message, ...transfer);
        }
    };
    window.requestOverlapState = action => new Promise((resolve, reject) => {
        const timeout = setTimeout(() => reject(new Error("Missing overlap observation")), 10000);
        sample = value => {
            clearTimeout(timeout);
            resolve(value);
        };
        machineWorker.postMessage({type:'verification-overlap-command', action});
    });

    const raf = window.requestAnimationFrame.bind(window);
    const held = [];
    window.holdOverlapDraws = false;
    window.heldOverlapDraws = 0;
    window.requestAnimationFrame = callback => raf(time => {
        if (!holdOverlapDraws) return callback(time);
        heldOverlapDraws++;
        held.push(callback);
    });
    window.releaseOverlapDraws = () => {
        holdOverlapDraws = false;
        for (const callback of held.splice(0)) raf(callback);
    };
    Object.defineProperty(navigator.clipboard, 'writeText', {
        value: async text => { globalThis.copiedText = text; },
    });
})();
"""

WORKER_OBSERVATION = """
            if (event.data?.type === 'verification-overlap-command') {
                if (event.data.action === 'hold') holdOverlapTick = true;
                if (event.data.action === 'release') {
                    holdOverlapTick = false;
                    tick();
                }
                postMessage({type: 'verification-overlap-state', value: overlapState()});
                return;
            }
"""


def insert_once(source, marker, replacement):
    assert source.count(marker) == 1, f"Browser overlap observation boundary changed: {marker}"
    return source.replace(marker, replacement)


def observe_overlap(context, *, delay_startup=False):
    initialization = []

    def observe_worker(route):
        nonlocal delay_startup
        response = route.fetch()
        source = response.text().replace("\r\n", "\n")
        source = ('import {host_worker_observe_overlap} from "./index.js";\n'
                  'const overlapState = () => JSON.parse(host_worker_observe_overlap());\n'
                  'let overlapTestFirstTick = true;\n'
                  'let holdOverlapTick = false;\n' + source)
        if delay_startup:
            delay_startup = False
            marker = "wasm = await init("
            source = insert_once(source, marker, 'await fetch("verification-worker-initialization");\n        ' + marker)
        marker = "function tick() {\n"
        source = insert_once(source, marker, marker + "    if (holdOverlapTick) return;\n")
        marker = "        const delay = host_worker_tick();"
        source = insert_once(source, marker, """
        const before = overlapTestFirstTick ? overlapState() : null;
        """ + marker.strip() + """
        if (overlapTestFirstTick) {
            overlapTestFirstTick = false;
            postMessage({type:'verification-overlap-first-slice', value: {before, after: overlapState()}});
        }""")
        marker = "        onmessage = event => {\n"
        source = insert_once(source, marker, marker + WORKER_OBSERVATION)
        route.fulfill(response=response, body=source)

    def observe_bridge(route):
        response = route.fetch()
        source = response.text()
        marker = "        submitOverlap = overlap;"
        source = insert_once(source, marker, """
        submitOverlap = active => {
            const accepted = overlap(active);
            overlapReport.admission.push({active, accepted});
            return accepted;
        };""")
        marker = "        const active = held.filter(lock => lock.name === name).length > 1;"
        source = insert_once(source, marker, marker + """
        overlapReport.locks = held.filter(lock => lock.name === name).length;""")
        route.fulfill(response=response, body=source)

    context.add_init_script(PAGE_OBSERVATION)
    context.route("**/verification-worker-initialization", lambda route: initialization.append(route))
    context.route("**/machine_worker.js", observe_worker)
    context.route("**/host_bridge.js", observe_bridge)
    return initialization


def new_page(context, url):
    page = context.new_page()
    page.goto(url)
    return page


def wait_state(page, condition):
    deadline = monotonic() + 30
    while monotonic() < deadline:
        page.wait_for_function("overlapReport.firstSlice !== null", polling=25)
        state = page.evaluate("requestOverlapState('sample')")
        if condition(state):
            return state
        page.wait_for_timeout(50)
    raise AssertionError(f"Worker did not reach the required overlap state: {state}")


def assert_stopped(page, state):
    page.wait_for_timeout(200)
    current = page.evaluate("requestOverlapState('sample')")
    assert not current["running"] and current["cck"] == state["cck"], (state, current)


def assert_worker_messages(page):
    report = page.evaluate("overlapReport")
    assert report["boots"] == [{"fields": ["memory", "module"], "module": True, "shared": True}], report
    assert report["wakes"] > 0 and not report["unexpected"], report


def assert_overlap_warning(page):
    page.bring_to_front()
    wait_for_gui_draw(page)
    assert copy_label(page, (640, 389)) == "This game is open in another tab"


def check_overlap_during_initialization(browser, url, output):
    context = browser.new_context(viewport=VIEWPORT, device_scale_factor=VIEWPORT_DEVICE_SCALE_FACTOR)
    with observed_context(context, output) as context:
        initialization = observe_overlap(context, delay_startup=True)
        first = new_page(context, url)
        first.wait_for_function("overlapReport.locks === 1 && overlapReport.boots.length === 1")
        duplicate = new_page(context, url)
        first.wait_for_function("overlapReport.locks === 2")
        duplicate.wait_for_function("overlapReport.locks === 2")
        assert len(initialization) == 1
        assert first.evaluate("overlapReport.firstSlice") is None
        assert first.evaluate("overlapReport.admission") == [{"active": True, "accepted": True}]

        assert_overlap_warning(first)
        assert_overlap_warning(duplicate)
        initialization.pop().fulfill(status=204)
        suspended = wait_state(first, lambda state: state["overlapping"])
        other = wait_state(duplicate, lambda state: state["overlapping"])
        initial = first.evaluate("overlapReport.firstSlice")
        assert not initial["before"]["overlapping"] and initial["after"]["overlapping"], initial
        assert initial["before"]["cck"] == initial["after"]["cck"] == 0, initial
        assert not initial["after"]["running"], initial
        assert first.evaluate("overlapReport.admission") == [{"active": True, "accepted": True}]
        assert_stopped(first, suspended)
        assert_stopped(duplicate, other)
        assert_worker_messages(duplicate)

        duplicate.close()
        running = wait_state(first, lambda state: state["running"] and state["cck"] > 0)
        assert not running["overlapping"], running
        assert_worker_messages(first)
        return {"first_slice": initial, "running_after_close": running}


def check_overlap_after_queue_space_returns(browser, url, output):
    context = browser.new_context(viewport=VIEWPORT, device_scale_factor=VIEWPORT_DEVICE_SCALE_FACTOR)
    with observed_context(context, output) as context:
        observe_overlap(context)
        first = new_page(context, url)
        running = wait_state(first, lambda state: state["running"] and state["cck"] > 0)
        first.evaluate("holdOverlapDraws = true")
        first.wait_for_function("heldOverlapDraws > 0", polling=25)
        held = first.evaluate("requestOverlapState('hold')")
        assert held["generation"] == running["generation"]
        queued = first.evaluate("""async generation => {
            const {host_page_fill_overlap_test_queue} = await import('./index.js');
            return host_page_fill_overlap_test_queue(BigInt(generation));
        }""", held["generation"])
        assert queued == 64, queued

        duplicate = new_page(context, url)
        first.wait_for_function("overlapReport.locks === 2 && overlapReport.admission.length >= 2", polling=25)
        attempts = first.evaluate("overlapReport.admission")
        assert attempts and all(sample == {"active": True, "accepted": False} for sample in attempts), attempts
        assert first.evaluate("requestOverlapState('sample')") == held
        first.evaluate("requestOverlapState('release')")
        first.wait_for_function("overlapReport.admission.some(item => item.active && item.accepted)", polling=25)
        suspended = wait_state(first, lambda state: state["overlapping"] and not state["running"])
        assert first.evaluate("overlapReport.admission.filter(item => item.accepted)") == [
            {"active": True, "accepted": True},
        ]
        assert first.evaluate("holdOverlapDraws && heldOverlapDraws > 0")
        assert_stopped(first, suspended)
        wait_state(duplicate, lambda state: state["overlapping"] and not state["running"])
        assert_worker_messages(duplicate)

        # GUI polling consumes replies. A prior reply can occupy one of the
        # 64 slots even though all test commands fit in the command queue.
        first.evaluate("releaseOverlapDraws()")
        completed = wait_state(first, lambda state: len(state["replies"]) >= 64)
        assert completed["replies"] == [[request, True] for request in range(64)], completed
        assert completed["overlapping"] and not completed["running"], completed
        assert completed["cck"] == suspended["cck"], (suspended, completed)

        duplicate.close()
        resumed = wait_state(first, lambda state: state["running"] and state["cck"] > suspended["cck"])
        assert resumed["generation"] == running["generation"]
        assert resumed["replies"] == completed["replies"]
        wait_for_gui_draw(first)

        first.keyboard.press("F5")
        paused = wait_state(first, lambda state: state["manually_paused"] and not state["running"])
        duplicate = new_page(context, url)
        wait_state(first, lambda state: state["overlapping"])
        wait_state(duplicate, lambda state: state["overlapping"])
        assert_worker_messages(duplicate)
        duplicate.close()
        after_close = wait_state(first, lambda state: not state["overlapping"])
        assert after_close["cck"] == paused["cck"] and after_close["manually_paused"]
        assert_stopped(first, after_close)
        wait_for_gui_draw(first)
        first.keyboard.press("F5")
        resumed_by_player = wait_state(first, lambda state: state["running"] and state["cck"] > paused["cck"])
        assert resumed_by_player["generation"] == running["generation"]
        assert_worker_messages(first)
        return {
            "command_count": queued,
            "suspended_with_draws_held": suspended,
            "replies_after_gui_polling": len(completed["replies"]),
            "manual_pause_cck": after_close["cck"],
        }

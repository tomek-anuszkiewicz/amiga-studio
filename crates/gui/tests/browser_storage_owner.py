"""Exercise two live storage owners using the emitted Player adapter and real IndexedDB."""

import argparse
from pathlib import Path
from shutil import copyfile
import sys
from tempfile import TemporaryDirectory

from playwright.sync_api import sync_playwright

from browser_test_server import serve_distribution

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tests/e2e"))
from browser_support import chromium_options


PAGE = """<canvas id="amiga_canvas"></canvas><script type="module">
import {package_task, poll_package_task, register_package, register_packaged_disk, start_machine_worker, write_host_track} from './host_bridge.js';
const quota = location.search === '?quota';
register_package(quota ? 'storage-quota-owner' : 'two-storage-owners');
const image = quota ? new Uint8Array(901120) : new Uint8Array([10, 11, 12, 13]);
if (quota) {
    // Chromium can compress the stored bytes. Keep this quota fixture large
    // on disk by filling the ADF with deterministic pseudorandom bytes.
    let state = 1;
    for (let offset = 1; offset < image.length; offset++) {
        state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
        image[offset] = state >>> 24;
    }
}
register_packaged_disk('disk', 'fixture.adf', image);
const memory = new WebAssembly.Memory({initial:1, maximum:1, shared:true});
const worker = start_machine_worker(null, memory, () => {}, () => {}, () => true);
let complete;
worker.addEventListener('message', ({data}) => {
    if (data.type === 'observed') complete(data.result);
});
window.command = async args => {
    if (args.command === 'write') {
        const result = await write_host_track(1, args.revision, current => {
            if (args.unchanged) return null;
            const bytes = current.slice();
            bytes[args.offset] = args.value;
            return args.append === undefined ? bytes : new Uint8Array([...bytes, args.append]);
        }, () => true);
        if (Array.isArray(result)) result[0] = Array.from(result[0]);
        return result;
    }
    return new Promise(resolve => { complete = resolve; worker.postMessage(args); });
};
window.runPackageTask = (action, argument = '') => new Promise(resolve => {
    const id = package_task(action, '', argument);
    const collect = () => {
        const result = poll_package_task(id);
        if (result === undefined) setTimeout(collect, 10);
        else resolve(JSON.parse(result));
    };
    collect();
});
window.holdDiskResult = message => {
    if (window.loseAll && message?.type === 'adf-result' && message.operation === 'write'
        && message.result !== undefined) return true;
    if (window.loseAck && message?.type === 'adf-result' && message.operation === 'write'
        && Array.isArray(message.result) && !message.confirmation) {
        window.loseAck = false;
        window.failConfirmation = true;
        return true;
    }
    return false;
};
const get = IDBObjectStore.prototype.get;
IDBObjectStore.prototype.get = function(key) {
    const query = get.call(this,key);
    if (window.failConfirmation && this.name === 'disks' && this.transaction.mode === 'readonly') {
        window.failConfirmation = false;
        this.transaction.abort();
    }
    return query;
};
const put = IDBObjectStore.prototype.put;
IDBObjectStore.prototype.put = function(...args) {
    const request = put.apply(this,args);
    if (window.hold && this.name === 'disks') {
        window.putPending = true;
        const keepOpen = () => {
            if (window.hold) get.call(this,args[1]).onsuccess = keepOpen;
        };
        keepOpen();
    }
    return request;
};
</script>"""


def call(page, command, **arguments):
    return page.evaluate("args => command(args)", {"command": command, **arguments})


def check_disk_and_preferences_quota(browser, origin):
    fresh = browser.new_context()
    try:
        page = fresh.new_page()
        client = fresh.new_cdp_session(page)
        client.send("Storage.overrideQuotaForOrigin", {"origin": origin.rstrip("/"), "quotaSize": 1})
        page.goto(origin + "?quota")
        page.wait_for_function("typeof command === 'function'")
        initial = page.evaluate("command({command:'read',writable:true}).then(row => [row[0].length, ...row.slice(1)])")
        assert initial == [901120, True, 0, "fixture.adf"]
        result = call(page, "write", revision=0, offset=0, value=9)
        assert isinstance(result, dict) and result["quota"] is True, str(result)[:140]
        assert "QuotaExceededError" in result["cause"]
        current = page.evaluate("command({command:'read',writable:false}).then(row => [row[0][0], row[2]])")
        assert current == [0, 0], "Quota failure changed the current bytes or committed revision"
        assert call(page, "release")
        preferences = page.evaluate("runPackageTask('preferences', JSON.stringify({mouse_sensitivity: 1.5}))")
        assert preferences["error"]["quota"] is True
        assert "QuotaExceededError" in preferences["error"]["cause"]
        assert page.evaluate("runPackageTask('open')").get("preferences") is None
    finally:
        fresh.close()


def check_storage_reservations(chromium, executable, distribution, *, visible=True):
    """Check writer exclusion, readable fallback and recovery after an unknown result."""
    bridges = list(distribution.glob("snippets/*/host_bridge.js"))
    assert len(bridges) == 1, f"Expected one emitted GUI storage adapter: {bridges}"
    with TemporaryDirectory() as temporary:
        root = Path(temporary)
        source = bridges[0].read_text(encoding="utf-8")
        marker = "function deliverDiskResult(receiver, message) {"
        assert source.count(marker) == 1
        (root / "host_bridge.js").write_text(source.replace(
            marker, marker + "\n    if (globalThis.holdDiskResult?.(message)) return;",
        ), encoding="utf-8")
        copyfile(Path(__file__).parent / "support/storage_owner_worker.js", root / "machine_worker.js")
        (root / "index.html").write_text(PAGE, encoding="utf-8")
        with serve_distribution(root) as origin:
            browser = chromium.launch(**chromium_options(chromium, executable, visible=visible))
            try:
                context = browser.new_context()
                first, second = context.new_page(), context.new_page()
                for page in [first, second]:
                    page.set_default_timeout(10000)
                    page.goto(origin)
                    page.wait_for_function("typeof command === 'function'")
                initial = [10, 11, 12, 13]
                assert call(first, "read", writable=True) == [initial, True, 0, "fixture.adf"]
                assert call(first, "write", revision=0, unchanged=True) == [initial, True, 0]
                assert call(second, "read", writable=True) == [initial, False, 0, "fixture.adf"]
                assert call(second, "read", writable=False) == [initial, False, 0, "fixture.adf"]

                first.evaluate("""() => {
                    window.hold = true;
                    window.completed = command({command:'write',revision:0,offset:1,value:20,append:14})
                        .then(result => { window.writeReturned = true; return result; });
                }""")
                first.wait_for_function("window.putPending === true")
                # Inspect the actual reservation while the other transaction holds
                # its write lock. Database reads queue behind that transaction.
                assert second.evaluate("""async () => (await navigator.locks.query()).held
                    .filter(lock => lock.name.includes('amiga-player-writer')).length""") == 1
                second.evaluate("""() => {window.waiting = command({command:'read',writable:true});}""")
                # Keep the transaction active longer than the worker's entire
                # confirmation window. Unresolved live work must stay pending.
                assert first.evaluate("""async () => {
                    await new Promise(resolve => setTimeout(resolve, 3300));
                    return !window.writeReturned;
                }""")
                first.evaluate("window.hold = false")
                # The adapter stores a complete revision. A valid Extended ADF
                # can grow when the disk codec expands a track allocation.
                committed = [10, 20, 12, 13, 14]
                assert first.evaluate("window.completed") == [committed, True, 1]
                assert second.evaluate("window.waiting") == [committed, False, 1, "fixture.adf"]
                assert call(second, "read", writable=True)[1:3] == [False, 1]

                first.evaluate("window.loseAck = true")
                failure = call(first, "write", revision=1, offset=2, value=21)
                assert failure["unknown"] and "outcome" in failure["cause"], failure
                # Revision 2 actually committed; only its acknowledgment and
                # confirming read failed. A new recording must start from it.
                expected = [10, 20, 21, 22, 14]
                assert call(first, "write", revision=-1, offset=3, value=22) == [expected, True, 3]
                # Once the database transaction has ended, suppress all result
                # messages. A stopped worker must still settle the attempt once.
                first.evaluate("window.loseAll = true")
                failure = call(first, "write", revision=3, offset=0, value=9)
                assert failure["unknown"] and "after confirmation" in failure["cause"], failure
                first.evaluate("window.loseAll = false")
                expected = [9, 20, 21, 22, 14]
                assert call(first, "release")
                second.wait_for_function("""async () => !(await navigator.locks.query()).held
                    .some(lock => lock.name.includes('amiga-player-writer'))""")
                assert call(second, "read", writable=True) == [expected, True, 4, "fixture.adf"]
                assert call(first, "read", writable=True) == [expected, False, 4, "fixture.adf"]
                assert call(second, "release")
                check_disk_and_preferences_quota(browser, origin)
                return {"committed_revisions": 4, "final_bytes": expected,
                        "disk_quota_rejected": True, "preferences_quota_rejected": True}
            finally:
                browser.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("distribution", type=Path)
    parser.add_argument("--browser-executable")
    args = parser.parse_args()
    with sync_playwright() as playwright:
        print(check_storage_reservations(playwright.chromium, args.browser_executable, args.distribution))

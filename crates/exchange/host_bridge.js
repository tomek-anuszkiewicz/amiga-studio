// Host notifications carry no machine state or image pixels.
export function wake_machine_worker() {
    packageWorker?.postMessage(null);
}

let dispatchRetry;
export function retry_disk_dispatch() {
    if (dispatchRetry !== undefined) return;
    dispatchRetry = setTimeout(() => {
        dispatchRetry = undefined;
        repaint?.();
    }, 1);
}
export function host_task_delay() {
    return new Promise(resolve => setTimeout(resolve, 1));
}

export function start_machine_worker(module, memory, notify, finished, input) {
    if (!crossOriginIsolated || !(memory.buffer instanceof SharedArrayBuffer)) {
        throw new Error('The machine worker requires cross-origin isolation and shared Wasm memory');
    }
    const worker = new Worker(new URL('machine_worker.js', document.baseURI), {type: 'module'});
    const stopInput = startInput(input);
    packageWorker = worker;
    repaint = notify;

    const complete = (success, message = '') => {
        worker.onmessage = null;
        worker.onerror = null;
        worker.terminate();
        packageWorker = undefined;
        repaint = undefined;
        for (const lock of reservations.values()) lock.release();
        reservations.clear();
        stopInput();
        finished(success, message);
    };
    worker.onmessage = event => {
        if (event.data.type === 'output') notify();
        else if (event.data.type === 'adf') void updateAdf(worker, event.data);
        else if (event.data.type === 'stopped') complete(true);
        else if (event.data.type === 'failed') {
            console.error(event.data.message);
            complete(false, event.data.message);
        }
    };
    worker.onerror = event => {
        console.error(event.message);
        complete(false, event.message);
    };
    try {
        worker.postMessage({module, memory, overlap:overlapping});
    } catch (error) {
        worker.terminate();
        throw error;
    }
    return worker;
}

let mouseEnabled = false;
let gamepadsEnabled = false;
let resetInput;
let releaseMouse;
let awaitingFullRelease;
let captureLost = false;
let lockRequest = 0;
export function take_pointer_capture_loss() { const lost = captureLost; captureLost = false; return lost; }
export function host_release_pending() { return awaitingFullRelease?.() ?? false; }
export function host_window_active() { return document.hasFocus() && !document.hidden; }
let updateInputTimer;
let pollMilliseconds = 0;
let inputGeneration = 0n;
export function set_host_input_enabled(mouse, gamepads, interval_ms, generation) {
    const generationChanged = inputGeneration !== generation;
    const mouseChanged = mouseEnabled !== mouse;
    const controllersChanged = gamepadsEnabled !== gamepads;
    inputGeneration = generation;
    if (generationChanged) resetInput?.();
    mouseEnabled = mouse;
    gamepadsEnabled = gamepads;
    pollMilliseconds = interval_ms;
    if (mouseChanged || generationChanged) {
        const canvas = document.getElementById('amiga_canvas');
        const attempt = ++lockRequest;
        if (mouse) {
            const failed = () => {
                if (attempt !== lockRequest || !mouseEnabled) return;
                captureLost = true;
                releaseMouse?.();
            };
            try {
                canvas.requestPointerLock()?.catch(failed);
            } catch { failed(); }
        } else {
            releaseMouse?.();
            if (document.pointerLockElement === canvas) document.exitPointerLock();
        }
    }
    if (mouseChanged || generationChanged || controllersChanged) updateInputTimer?.();
}

function startInput(collect) {
    const MAX_EVENTS = 1024;
    const controllerConnections = new Map();
    const canvas = document.getElementById('amiga_canvas');
    const listeners = [];
    let pending = [];
    awaitingFullRelease = () => pending.some(event => event[0] === 'release');

    let retry;
    let timer;
    let schedule = 0;
    let nextPoll = 0;
    const sampling = new MessageChannel();
    const active = () => mouseEnabled && host_window_active() && document.pointerLockElement === canvas;
    const flush = () => {
        clearTimeout(retry);
        while (pending.length && collect(...pending[0])) pending.shift();
        if (pending.length) retry = setTimeout(flush, 1);
    };
    const push = event => {
        if (event[0] === 'mouse-release') {
            pending = pending.filter(queued => queued[0] !== 'motion' && queued[0] !== 'mouse');
            if (!pending.some(queued => queued[0] === 'release' || queued[0] === 'mouse-release')) {
                if (pending.length === MAX_EVENTS) pending = [['release', '', 0, 0, 0, inputGeneration]];
                else pending.push([...event, inputGeneration]);
            }
        } else if (pending.length === MAX_EVENTS || event[0] === 'release') {
            pending = [['release', '', 0, 0, 0, inputGeneration]];
        } else pending.push([...event, inputGeneration]);
        flush();
    };
    const listen = (target, type, callback, capture = false) => {
        target.addEventListener(type, callback, capture);
        listeners.push(() => target.removeEventListener(type, callback, capture));
    };
    // Rust's shared keyboard policy chooses GUI commands or guest input.
    for (const type of ['keydown', 'keyup']) listen(window, type, event => {
        const key = JSON.stringify({physical: event.code, logical: event.key || '',
            pressed: type === 'keydown', repeat: !!event.repeat, synthetic: false});
        if (collect('key', key, 0, 0, Number(host_window_active()), inputGeneration)) {
            event.preventDefault();
            // Eframe otherwise turns this DOM event into a widget key event.
            event.stopImmediatePropagation();
        }
    }, true);
    listen(canvas, 'pointermove', event => {
        if (active()) push(['motion', '', event.movementX, event.movementY, 0]);
    });
    for (const type of ['pointerdown', 'pointerup']) listen(canvas, type, event => {
        if (!active()) return;
        if (event.button === 1) {
            if (type === 'pointerdown') {
                captureLost = true;
                releaseMouse();
                document.exitPointerLock();
            }
            event.preventDefault();
            return;
        }
        push(['mouse', '', 0, 0, event.buttons & 3]);
    });
    releaseMouse = () => push(['mouse-release', '', 0, 0, 0]);
    resetInput = () => {
        pending = [];
        captureLost = false;
        clearTimeout(retry);
    };
    const focusChanged = focused => {
        collect('focus', '', 0, 0, Number(focused), inputGeneration);
        if (!focused) {
            push(['release', '', 0, 0, 0]);
            if (document.pointerLockElement === canvas) document.exitPointerLock();
        }
        updateInputTimer();
    };
    listen(window, 'blur', () => focusChanged(false));
    listen(window, 'focus', () => focusChanged(host_window_active()));
    listen(document, 'visibilitychange', () => focusChanged(host_window_active()));
    const losePointerLock = () => {
        if (!mouseEnabled) return;
        captureLost = true;
        releaseMouse();
    };
    listen(document, 'pointerlockchange', () => {
        if (document.pointerLockElement !== canvas) losePointerLock();
        else if (!mouseEnabled) document.exitPointerLock();
    });
    listen(document, 'pointerlockerror', losePointerLock);
    listen(canvas, 'contextmenu', event => { if (active()) event.preventDefault(); });
    const sampleGamepads = () => {
        const pads = Array.from(navigator.getGamepads?.() || []).filter(pad => pad?.connected);
        return pads.map(pad => {
            let connection = controllerConnections.get(pad.index);
            if (!connection || connection.id !== pad.id) {
                connection = {id: pad.id, token: crypto.randomUUID()};
                controllerConnections.set(pad.index, connection);
            }
            return {identity: `${connection.token}:${pad.index}:${pad.id}`, name: pad.id, axes: Array.from(pad.axes), buttons: pad.buttons.map(button => button.pressed)};
        });
    };
    // Sampling runs on its own host timer, independently of requestAnimationFrame.
    const poll = () => {
        push(['pads', JSON.stringify({devices: sampleGamepads(), focused: host_window_active()}), 0, 0, 0]);
    };
    listen(window, 'gamepadconnected', event => {
        controllerConnections.set(event.gamepad.index, {id: event.gamepad.id, token: crypto.randomUUID()});
        poll();
    });
    listen(window, 'gamepaddisconnected', event => {
        controllerConnections.delete(event.gamepad.index);
        push(['release', '', 0, 0, 0]);
        poll();
    });
    updateInputTimer = () => {
        clearTimeout(timer);
        schedule++;
        if (!document.hidden) {
            nextPoll = performance.now();
            sampling.port2.postMessage(schedule);
        }
    };
    sampling.port1.onmessage = event => {
        if (event.data !== schedule || document.hidden) return;
        poll();
        nextPoll = Math.max(nextPoll + ((active() || gamepadsEnabled) ? pollMilliseconds : 250), performance.now());
        const token = schedule;
        // Keep timer nesting independent of the sampling task.
        timer = setTimeout(() => sampling.port2.postMessage(token), Math.max(0, Math.ceil(nextPoll - performance.now())));
    };
    updateInputTimer();
    return () => {
        clearTimeout(timer);
        clearTimeout(retry);
        sampling.port1.close();
        sampling.port2.close();
        listeners.forEach(remove => remove());
        resetInput = undefined;
        releaseMouse = undefined;
        awaitingFullRelease = undefined;
        updateInputTimer = undefined;
    };
}

export function host_now() {
    return performance.now() / 1000;
}

export function notify_gui() {
    postMessage({type: 'output'});
}

// Called by the panic hook before panic_abort traps. Worker-local JS storage
// survives the trap and needs no Rust owner, mailbox, stack or TLS cleanup.
export function report_machine_failure(message) {
    if (typeof document === 'undefined') {
        globalThis.machineFailureMessage ??= message;
    } else {
        console.error(message);
    }
}

// The page owns this game's durable records. Its storage task applies the disk
// codec to the current revision before committing the replacement.
let database;
let packagedGame;
const suppliedDisks = [];
const reservations = new Map();
const attempts = new Map();
const workerOperations = new Map();

function openDatabase() {
    if (!database) {
        database = new Promise((resolve, reject) => {
            const request = indexedDB.open('amiga-player', 1);
            request.onupgradeneeded = () => {
                for (const name of ['disks', 'progress', 'preferences']) {
                    request.result.createObjectStore(name);
                }
            };
            request.onsuccess = () => resolve(request.result);
            request.onerror = () => reject(request.error);
        }).catch(error => { database = undefined; throw error; });
    }
    return database;
}

async function transaction(name, mode, start) {
    const db = await openDatabase();
    return new Promise((resolve, reject) => {
        const tx = db.transaction(name, mode);
        let value;
        let failure;
        tx.oncomplete = () => resolve(value);
        tx.onerror = event => { failure ??= event.target.error; };
        tx.onabort = () => reject(failure || tx.error || new Error('IndexedDB transaction aborted'));
        const guard = callback => event => {
            try { callback(event.target.result); }
            catch (error) { failure = error; tx.abort(); }
        };
        try { start(tx.objectStore(name), result => { value = result; }, guard); }
        catch (error) { failure = error; tx.abort(); }
    });
}

const readRecord = (store, key) => transaction(store, 'readonly', (records, done, guard) => {
    records.get(key).onsuccess = guard(done);
});

function describe(error) {
    return {cause: String(error), quota: error instanceof DOMException && error.name === 'QuotaExceededError'};
}

export function register_package(id) {
    packagedGame = id;
    const channel = new BroadcastChannel('amiga-player-' + id);
    const name = JSON.stringify(['amiga-player-instance', id]);
    // Shared locks represent live documents, including a tab which is hidden.
    // The browser releases its lock automatically even when the process exits.
    const count = async () => {
        const {held} = await navigator.locks.query();
        const active = held.filter(lock => lock.name === name).length > 1;
        if (active !== overlapping) {
            overlapping = active;
            packageWorker?.postMessage({type:'game-overlap',active});
            repaint?.();
        }
    };
    channel.onmessage = count;
    const ready = new Promise((resolve, reject) => {
        navigator.locks.request(name, {mode: 'shared'}, async () => {
            await count();
            channel.postMessage(null);
            resolve();
            await new Promise(() => {});
        }).catch(reject);
    });
    instanceReady = ready;
    document.addEventListener('fullscreenchange', () => {
        if (!document.fullscreenElement && document.pointerLockElement) document.exitPointerLock();
    });
    window.addEventListener('pagehide', () => channel.postMessage(null), {once:true});
    setInterval(count, 400);
}
let overlapping = false;
let packageWorker;
let repaint;
let instanceReady;
export function package_overlapping() { return overlapping; }

export function register_packaged_disk(id, name, bytes) {
    const data = bytes.slice();
    suppliedDisks.push({id, name, data, digest: crypto.subtle.digest('SHA-256', data)
        .then(hash => Array.from(new Uint8Array(hash), byte => byte.toString(16).padStart(2, '0')).join(''))});
}

function image(disk, base, record) {
    if (record === undefined) return {base, revision: 0, bytes: disk.data};
    if (record.base !== base) throw new Error('The saved disk belongs to different base bytes: ' + disk.id);
    // The disk codec validates the current ADF. A recording may grow an Extended ADF track.
    if (!(record.bytes instanceof Uint8Array) ||
        !Number.isSafeInteger(record.revision) || record.revision < 1 || typeof record.request !== 'string')
        throw new Error('The saved disk record is invalid: ' + disk.id);
    return record;
}

async function reserve(file) {
    let owned = reservations.get(file);
    if (owned) { owned.count++; return true; }
    const key = JSON.stringify(['amiga-player-writer', packagedGame, suppliedDisks[file - 1].id]);
    return new Promise((resolve, reject) => {
        navigator.locks.request(key, {ifAvailable:true}, lock => {
            if (!lock) { resolve(false); return; }
            return new Promise(release => {
                reservations.set(file, {count:1, release});
                resolve(true);
            });
        }).catch(reject);
    });
}

function release(file) {
    const lock = reservations.get(file);
    if (lock && --lock.count === 0) {
        reservations.delete(file);
        for (const attempt of attempts.values()) {
            if (attempt.file !== file || !attempt.transaction || attempt.result) continue;
            try { attempt.transaction.abort(); attempt.invalidated = true; }
            catch (error) { if (error.name !== 'InvalidStateError') throw error; }
        }
        lock.release();
    }
}

export function poll_adf_read(file, writable) {
    let pending = workerOperations.get(file);
    if (!pending) {
        const request = crypto.randomUUID();
        pending = {request};
        workerOperations.set(file, pending);
        globalThis.receiveAmigaAdfResult = message => {
            const active = workerOperations.get(message.file);
            if (active && active.request === message.request) active.result = message.result;
        };
        postMessage({type:'adf', operation:'read', file, writable, request});
        return undefined;
    }
    if (pending.result === undefined) return undefined;
    workerOperations.delete(file);
    return pending.result;
}

export function retain_adf_write(file) { postMessage({type:'adf', operation:'retain', file}); }
export function release_adf_write(file) { postMessage({type:'adf', operation:'release', file}); }

// Storage receives a closed track on the page even when animation frames are held.
// Each request retains the original package record and checks its committed revision.
export function write_host_track(file, revision, apply, valid) {
    const request = crypto.randomUUID();
    const settled = new Int32Array(new SharedArrayBuffer(Int32Array.BYTES_PER_ELEMENT));
    return new Promise(resolve => {
        let confirmations = 0;
        const timer = setInterval(() => {
            if (Atomics.load(settled, 0) === 0) return;
            if (++confirmations <= 3) send('confirm');
            else finish({cause:'Could not establish the disk write outcome after confirmation', unknown:true});
        }, 750);
        function finish(result) {
            clearInterval(timer);
            attempts.delete(request);
            resolve(result);
        }
        const receiver = {postMessage(message) {
            if (message.current) {
                const output = apply(message.current);
                if (output === null) {
                    if (valid()) finish([message.current, true, message.revision]);
                    else finish({cause:'The original disk mount is no longer authorized'});
                } else send('publish', {output});
            } else {
                finish(message.result);
            }
        }};
        function send(operation, extra = {}) {
            updateAdf(receiver, {operation, file, request, revision, settled, valid, ...extra});
        }
        send('write');
    });
}

function deliverDiskResult(receiver, message) {
    receiver.postMessage(message);
}

async function updateAdf(worker, {operation, file, request, writable, revision, output, settled, valid}) {
    if (operation === 'retain') {
        const lock = reservations.get(file);
        if (lock) lock.count++;
        return;
    }
    if (operation === 'release') { release(file); return; }
    if (operation === 'settled') { attempts.delete(request); return; }
    const action = operation === 'read' ? 'read' : 'write';
    const send = data => deliverDiskResult(worker, {type:'adf-result', operation:action, file, request, ...data});
    let attempt = attempts.get(request);
    if (operation === 'confirm') {
        if (attempt && !attempt.result) return; // A live transaction still owns its outcome.
        if (attempt?.result && !Array.isArray(attempt.result)) {
            send({result:attempt.result, confirmation:true});
            return;
        }
        try {
            const disk = suppliedDisks[file - 1];
            const record = image(disk, await disk.digest, await readRecord('disks', [packagedGame,disk.id]));
            if (record.request === request && (!attempt || record.revision === attempt.revision + 1)) {
                send({result:[record.bytes, true, record.revision], confirmation:true});
            } else {
                send({result:{cause:'Could not correlate the disk write with its committed revision', unknown:true}, confirmation:true});
            }
        } catch (error) {
            send({result:{cause:'Could not establish the disk write outcome: ' + error, unknown:true}, confirmation:true});
        }
        return;
    }
    if (operation === 'write') { attempt = {revision, file}; attempts.set(request, attempt); }
    try {
        const disk = suppliedDisks[file - 1];
        if (!disk) throw new Error('Unknown package disk');
        const base = await disk.digest;
        const key = [packagedGame, disk.id];
        if (operation === 'publish') {
            if (attempt?.publishing) return;
            if (attempt) attempt.publishing = true;
            if (!attempt) throw new Error('Unknown disk write attempt');
            if (typeof output === 'string') throw new Error(output);
            if (!valid() || !reservations.has(file)) throw new Error('The original disk mount is no longer authorized');
            await transaction('disks', 'readwrite', (store, done, guard) => {
                attempt.transaction = store.transaction;
                store.get(key).onsuccess = guard(record => {
                    if (!valid() || !reservations.has(file)) throw new Error('The original disk mount is no longer authorized');
                    const current = image(disk, base, record);
                    if (current.revision !== attempt.revision) throw new Error('The committed disk revision changed');
                    store.put({base, revision:current.revision + 1, request, bytes:output}, key);
                });
            });
            attempt.result = [output, true, attempt.revision + 1];
            Atomics.store(settled, 0, 1);
            send({result:attempt.result});
            return;
        }
        if (operation === 'read') {
            const acquired = writable && await reserve(file);
            try {
                const current = image(disk, base, await readRecord('disks', key));
                send({result:[current.bytes, acquired, current.revision, disk.name]});
            } catch (error) {
                if (acquired) release(file);
                throw error;
            }
        } else {
            const current = image(disk, base, await readRecord('disks', key));
            if (!reservations.has(file)) {
                const lost = new Error('The disk writer reservation was lost');
                lost.accessLost = true;
                throw lost;
            }
            if (revision !== -1 && current.revision !== revision) throw new Error('The committed disk revision changed');
            attempt.revision = current.revision;
            send({current:current.bytes, revision:current.revision});
        }
    } catch (error) {
        const result = {...describe(error), accessLost: !!error.accessLost};
        if (attempt?.invalidated) result.cause = 'The original disk mount is no longer authorized';
        if (attempt) attempt.result = result;
        if (settled) Atomics.store(settled, 0, 1);
        send({result});
    }
}

function catalog(store, done, guard) {
    const entries = [];
    const request = store.openCursor(IDBKeyRange.bound([packagedGame], [packagedGame, []]));
    request.onsuccess = guard(cursor => {
        if (!cursor) { done(entries); return; }
        const {timestamp, preview} = cursor.value;
        entries.push({slot:cursor.key[1], timestamp:new Date(timestamp).toLocaleString(), preview:preview ?? ""});
        cursor.continue();
    });
}

const pendingTasks = new Map();
let nextTask = 0;
export function package_task(action, slot, argument) {
    const id = ++nextTask;
    (async () => {
        if (action === 'open') {
            await instanceReady;
            return {entries:await transaction('progress','readonly',catalog), preferences:await readRecord('preferences', packagedGame)};
        }
        if (action === 'preferences') {
            await transaction('preferences', 'readwrite', store => store.put(argument, packagedGame));
            return {};
        }
        if (action === 'load') {
            const record = await readRecord('progress', [packagedGame, slot]);
            if (!record) throw new Error('The selected save is unavailable');
            await validateBases(record);
            return {document:record.document};
        }
        if (action === 'delete') {
            if (!slot.startsWith('save-')) throw new Error('Only ordinary saves can be deleted');
            const entries = await transaction('progress', 'readwrite', (store, done, guard) => {
                store.delete([packagedGame, slot]);
                catalog(store, done, guard);
            });
            return {entries};
        } else {
            const header = JSON.parse(argument).header;
            const key = slot === 'ordinary' ? 'save-' + crypto.randomUUID() : slot;
            const bases = Object.create(null);
            for (const diskId of header.association.mounted.filter(Boolean)) {
                const disk = suppliedDisks.find(disk => disk.id === diskId);
                if (!disk) throw new Error('Unknown disk in snapshot: ' + diskId);
                bases[diskId] = await disk.digest;
            }
            const entries = await transaction('progress', 'readwrite', (store, done, guard) => {
                store.put({
                    bases, document:argument, preview:header.screenshot_png,
                    timestamp:new Date(header.timestamp * 1000).toISOString()
                }, [packagedGame, key]);
                catalog(store, done, guard);
            });
            return {entries};
        }
    })().then(value => pendingTasks.set(id, JSON.stringify(value)),
        error => pendingTasks.set(id, JSON.stringify({error:describe(error)}))).then(() => repaint?.());
    return id;
}

async function validateBases(record) {
    for (const diskId of JSON.parse(record.document).header.association.mounted.filter(Boolean)) {
        const disk = suppliedDisks.find(disk => disk.id === diskId);
        if (!disk || record.bases?.[diskId] !== await disk.digest)
            throw new Error('This save requires different disk bytes: ' + diskId);
    }
}

export function poll_package_task(id) {
    const result = pendingTasks.get(id);
    pendingTasks.delete(id);
    return result;
}

export function toggle_game_fullscreen() {
    const operation = document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen();
    operation.catch(error => console.error(String(error)));
}

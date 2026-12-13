// Read and update complete floppy images in the game's shared IndexedDB.
let storage;
const reservations = new Map();
const attempts = new Map();

export function initialize_disk_storage(shared) {
    storage = shared;
}

export function finish_disk_storage() {
    for (const file of reservations.keys()) {
        reservations.get(file).count = 1;
        release(file);
    }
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
    const key = JSON.stringify(['amiga-player-writer', storage.game(), storage.disk(file).id]);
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
    if (!lock) return;
    const final = --lock.count === 0;
    for (const attempt of attempts.values()) {
        if (attempt.file !== file || !attempt.transaction || attempt.result) continue;
        if (!final && attempt.valid()) continue;
        try { attempt.transaction.abort(); attempt.invalidated = true; }
        catch (error) { if (error.name !== 'InvalidStateError') throw error; }
    }
    if (final) {
        reservations.delete(file);
        lock.release();
    }
}

// Opening a mount candidate takes place on the page. A successful read
// transfers its reservation to the prepared candidate.
export async function verify_progress_base(file, expected) {
    const disk = storage.disk(file);
    if (!disk || expected !== await disk.digest)
        throw 'This save requires different disk bytes: ' + (disk?.id ?? file);
}

export async function read_host_adf(file, writable) {
    let acquired = false;
    try {
        const disk = storage.disk(file);
        if (!disk) throw new Error('Unknown package disk');
        const base = await disk.digest;
        acquired = writable && await reserve(file);
        const current = image(disk, base, await storage.readRecord('disks', [storage.game(), disk.id]));
        return [current.bytes, acquired, current.revision, disk.name];
    } catch (error) {
        if (acquired) release(file);
        return storage.describe(error);
    }
}

export function release_adf_write(file) { release(file); }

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

async function updateAdf(receiver, {operation, file, request, revision, output, settled, valid}) {
    const send = data => receiver.postMessage(data);
    let attempt = attempts.get(request);
    if (operation === 'confirm') {
        if (attempt && !attempt.result) return; // A live transaction still owns its outcome.
        if (attempt?.result && !Array.isArray(attempt.result)) {
            send({result:attempt.result, confirmation:true});
            return;
        }
        try {
            const disk = storage.disk(file);
            const record = image(disk, await disk.digest, await storage.readRecord('disks', [storage.game(),disk.id]));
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
    if (operation === 'write') { attempt = {revision, file, valid}; attempts.set(request, attempt); }
    try {
        const disk = storage.disk(file);
        if (!disk) throw new Error('Unknown package disk');
        const base = await disk.digest;
        const key = [storage.game(), disk.id];
        if (operation === 'publish') {
            if (attempt?.publishing) return;
            if (attempt) attempt.publishing = true;
            if (!attempt) throw new Error('Unknown disk write attempt');
            if (typeof output === 'string') throw new Error(output);
            if (!valid() || !reservations.has(file)) throw new Error('The original disk mount is no longer authorized');
            await storage.transaction('disks', 'readwrite', (store, done, guard) => {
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
        const current = image(disk, base, await storage.readRecord('disks', key));
        if (!reservations.has(file)) {
            const lost = new Error('The disk writer reservation was lost');
            lost.accessLost = true;
            throw lost;
        }
        if (revision !== -1 && current.revision !== revision) throw new Error('The committed disk revision changed');
        attempt.revision = current.revision;
        send({current:current.bytes, revision:current.revision});
    } catch (error) {
        const result = {...storage.describe(error), accessLost: !!error.accessLost};
        if (attempt?.invalidated) result.cause = 'The original disk mount is no longer authorized';
        if (attempt) attempt.result = result;
        if (settled) Atomics.store(settled, 0, 1);
        send({result});
    }
}

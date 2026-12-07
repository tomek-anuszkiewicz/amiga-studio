import init, {host_worker_start, host_worker_tick, host_worker_overlap} from './gui.js';

let wasm;
let timer;
let schedule = 0;
const immediate = new MessageChannel();
immediate.port1.onmessage = event => {
    if (event.data === schedule) tick();
};
const WAIT_FOR_EVENT = -1;
const STOPPED = -2;

function tick() {
    clearTimeout(timer);
    schedule++;
    try {
        const delay = host_worker_tick();
        if (delay === STOPPED) {
            // Release this instance's stack and TLS after the last Rust call.
            wasm.__wbindgen_thread_destroy();
            postMessage({type: 'stopped'});
            close();
        } else if (delay === 0) {
            // Message tasks avoid the nested-timer minimum delay between slices.
            immediate.port2.postMessage(schedule);
        } else if (delay !== WAIT_FOR_EVENT) {
            // Schedule the timer from a message task, avoiding the nested 4 ms clamp.
            const token = schedule;
            timer = setTimeout(() => immediate.port2.postMessage(token), Math.ceil(delay));
        }
    } catch (error) {
        postMessage({type: 'failed', message: globalThis.machineFailureMessage || String(error.stack || error)});
        close();
    }
}

onmessage = async event => {
    // Early wakes remain represented in the shared queues and stop flag.
    // The first tick reads them after this one initialization has completed.
    let overlap = event.data.overlap;
    onmessage = event => { if (event.data?.type === "game-overlap") overlap = event.data.active; };
    try {
        wasm = await init({module_or_path: event.data.module, memory: event.data.memory});
        host_worker_start();
        if (overlap) host_worker_overlap(true);
        addEventListener('amiga-storage-settled', tick);
        onmessage = event => {
            if (event.data?.type === 'game-overlap') host_worker_overlap(event.data.active);
            if (event.data?.type === 'adf-result') globalThis.receiveAmigaAdfResult(event.data);
            tick();
        };
        tick();
    } catch (error) {
        postMessage({type: 'failed', message: globalThis.machineFailureMessage || String(error.stack || error)});
        close();
    }
};

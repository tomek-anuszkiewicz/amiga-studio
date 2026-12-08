// Exercise the emitted storage adapter without advancing an emulated machine.
// Writes are exercised by the page. This worker requests the production reads and reservations.
import {poll_adf_read, release_adf_write} from './host_bridge.js';

let pending;
onmessage = ({data}) => {
    if (data.type === 'adf-result') {
        globalThis.receiveAmigaAdfResult(data);
    } else if (data.command) {
        pending = data;
    } else {
        return;
    }
    poll();
};

function poll() {
    if (!pending) return;
    const {command, writable} = pending;
    let result;
    if (command === 'read') {
        result = poll_adf_read(1, writable);
    } else if (command === 'release') {
        release_adf_write(1);
        result = true;
    }
    if (result !== undefined) {
        if (Array.isArray(result)) result[0] = Array.from(result[0]);
        pending = undefined;
        postMessage({type:'observed', result});
    }
}

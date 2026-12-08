// Exercise the emitted storage adapter without advancing an emulated machine.
// The normal worker owns the disk codec. This fixture supplies known changed
// bytes so reservation, revision and complete-image results are independent.
import {poll_adf_read, poll_adf_write, release_adf_write} from './host_bridge.js';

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
addEventListener('amiga-storage-settled', poll);

function poll() {
    if (!pending) return;
    const {command, writable, revision, offset, value, append} = pending;
    let result;
    if (command === 'read') {
        result = poll_adf_read(1, writable);
    } else if (command === 'release') {
        release_adf_write(1);
        result = true;
    } else {
        result = poll_adf_write(1, revision, bytes => {
            bytes[offset] = value;
            return append === undefined ? bytes : new Uint8Array([...bytes, append]);
        });
    }
    if (result !== undefined) {
        if (Array.isArray(result)) result[0] = Array.from(result[0]);
        pending = undefined;
        postMessage({type:'observed', result});
    }
}

// Reply at the worker boundary without changing the owner or scheduling a tick.
import {host_worker_observe} from "./index.js";

export function replyToOwnerObservation(message) {
    if (message?.type !== "observe-owner") return false;
    const {id, quickRestore} = message;
    try {
        postMessage({type: "owner-observation", id, value: host_worker_observe(quickRestore)});
    } catch (error) {
        postMessage({type: "owner-observation", id, error: String(error)});
    }
    return true;
}

// Reply at the worker boundary without changing the owner or scheduling a tick.
import {
    host_worker_observe,
    host_worker_start_recording_gate_observation,
    host_worker_take_recording_gate_observations,
} from "./index.js";

export function replyToOwnerObservation(message) {
    const type = message?.type;
    if (type !== "observe-owner" && type !== "start-recording-gates" && type !== "observe-recording-gates")
        return false;
    const {id, quickRestore} = message;
    try {
        let value;
        if (type === "observe-owner") value = host_worker_observe(quickRestore);
        else if (type === "start-recording-gates") host_worker_start_recording_gate_observation();
        else value = host_worker_take_recording_gate_observations();
        postMessage({type: "owner-observation", id, value});
    } catch (error) {
        postMessage({type: "owner-observation", id, error: String(error)});
    }
    return true;
}

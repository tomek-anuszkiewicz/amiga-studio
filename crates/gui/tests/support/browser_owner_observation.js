// Reply at the worker boundary without changing the owner or scheduling a tick.
import {
    host_worker_observe,
    host_worker_observe_df0_track_zero,
    host_worker_observe_guest_disk_read,
    host_worker_observe_video,
    host_worker_start_recording_gate_observation,
    host_worker_take_recording_gate_observations,
} from "./index.js";

export function replyToOwnerObservation(message) {
    const {type, id, quickRestore} = message ?? {};
    try {
        let value;
        switch (type) {
            case "observe-owner": value = host_worker_observe(quickRestore); break;
            case "observe-video": value = host_worker_observe_video(); break;
            case "observe-df0-track-zero": value = host_worker_observe_df0_track_zero(); break;
            case "observe-guest-disk-read": value = host_worker_observe_guest_disk_read(); break;
            case "start-recording-gates": host_worker_start_recording_gate_observation(); break;
            case "observe-recording-gates": value = host_worker_take_recording_gate_observations(); break;
            default: return false;
        }
        postMessage({type: "owner-observation", id, value});
    } catch (error) {
        postMessage({type: "owner-observation", id, error: String(error)});
    }
    return true;
}

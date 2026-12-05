import init, {run_mixed_load_fps} from './machine_loop.js';

try {
    if (!crossOriginIsolated) throw new Error('Missing cross-origin isolation');
    await init();
    postMessage({report: JSON.parse(run_mixed_load_fps())});
} catch (error) {
    postMessage({error: String(error)});
}

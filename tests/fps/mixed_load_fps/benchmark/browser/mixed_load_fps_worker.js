import init, {run_mixed_load_fps} from './machine_loop.js';

const peak = new URL(import.meta.url).searchParams.has('peak');
try {
    if (!crossOriginIsolated) throw new Error('Missing cross-origin isolation');
    await init();
    postMessage({report: JSON.parse(run_mixed_load_fps(peak))});
} catch (error) {
    postMessage({error: String(error)});
}

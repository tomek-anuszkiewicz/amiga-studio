self.addEventListener('message', async ({data: {moduleUrl, wasmUrl, workload, peak = false}}) => {
    try {
        if (!self.crossOriginIsolated) throw new Error('Missing cross-origin isolation');
        const {default: init, run_floppy} = await import(moduleUrl);
        await init({module_or_path: wasmUrl});
        self.postMessage({report: JSON.parse(run_floppy(workload, peak))});
    } catch (error) {
        self.postMessage({error: String(error)});
    }
}, {once: true});

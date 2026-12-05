self.addEventListener('message', async ({data: {moduleUrl, wasmUrl, workload}}) => {
    try {
        if (!self.crossOriginIsolated) throw new Error('Missing cross-origin isolation');
        const {default: init, run_floppy} = await import(moduleUrl);
        await init({module_or_path: wasmUrl});
        self.postMessage({report: JSON.parse(run_floppy(workload))});
    } catch (error) {
        self.postMessage({error: String(error)});
    }
}, {once: true});

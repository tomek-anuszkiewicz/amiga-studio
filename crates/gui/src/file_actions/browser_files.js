let selectionPrefix;

export function disk_selection_prefix() {
    return selectionPrefix ??= `browser-${crypto.randomUUID()}-`;
}

export function pick_file(kind, title, extensions, multiple) {
    if (typeof window.showOpenFilePicker === "function") {
        const options = {
            id: `amiga-${kind}`,
            multiple,
            types: [{ description: title, accept: { "application/octet-stream": extensions } }],
        };
        // Call before any await so the browser still has the user's activation.
        return window.showOpenFilePicker(options).then(async handles => {
            if (multiple) {
                // A successful picker selection renews the window's activation.
                // Request access for each ADF before awaiting any permission result.
                const permission = { mode: "readwrite" };
                await Promise.all(handles.map(async handle => {
                    if (!/\.adf$/i.test(handle.name) || !handle.requestPermission) return;
                    try {
                        await handle.requestPermission(permission);
                    } catch {
                        // A denied write request still permits reading the selected file.
                    }
                }));
                return handles;
            }
            return [await handles[0].getFile()];
        }, error => {
            if (error.name === "AbortError") return null;
            throw error;
        });
    }

    return new Promise(resolve => {
        const input = document.createElement("input");
        input.type = "file";
        input.title = title;
        input.hidden = true;
        input.accept = extensions.join(",");
        input.multiple = multiple;
        const finish = result => {
            input.onchange = null;
            input.oncancel = null;
            input.remove();
            resolve(result);
        };
        input.onchange = () => {
            const files = Array.from(input.files);
            finish(files.length === 0 ? null : files);
        };
        input.oncancel = () => finish(null);
        document.body.appendChild(input);
        input.click();
    });
}

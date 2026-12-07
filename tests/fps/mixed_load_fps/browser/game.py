"""Launch a foreground browser for a Mixed Load FPS Game observation."""

from contextlib import contextmanager, nullcontext
import json
import sys
import time

from ... import execution


@contextmanager
def watch_windows_foreground(browser, page):
    import ctypes
    from ctypes import wintypes

    connection = browser.new_browser_cdp_session()
    try:
        processes = connection.send("SystemInfo.getProcessInfo")["processInfo"]
        pid = next((process["id"] for process in processes if process["type"] == "browser"), None)
    finally:
        connection.detach()
    window = execution.windows_game_window(pid) if pid is not None else None
    if window is None:
        raise RuntimeError("Could not find the Windows browser Game window")

    user32 = ctypes.windll.user32
    user32.GetForegroundWindow.restype = wintypes.HWND
    page.bring_to_front()
    execution.request_windows_game_focus(window)
    if user32.GetForegroundWindow() != window:
        print("[INFO] Bring the Mixed Load FPS browser window to the foreground.", flush=True)
        deadline = time.monotonic() + 5
        while user32.GetForegroundWindow() != window:
            if time.monotonic() >= deadline:
                raise RuntimeError("Browser Game did not gain Windows foreground focus")
            time.sleep(0.05)

    event_system_foreground = 3
    winevent_outofcontext = 0
    pm_remove = 1
    callback_type = ctypes.WINFUNCTYPE(None, wintypes.HANDLE, wintypes.DWORD, wintypes.HWND,
                                      wintypes.LONG, wintypes.LONG, wintypes.DWORD, wintypes.DWORD)
    user32.SetWinEventHook.argtypes = (wintypes.DWORD, wintypes.DWORD, wintypes.HMODULE, callback_type,
                                      wintypes.DWORD, wintypes.DWORD, wintypes.DWORD)
    user32.SetWinEventHook.restype = wintypes.HANDLE
    user32.UnhookWinEvent.argtypes = (wintypes.HANDLE,)
    user32.PeekMessageW.argtypes = (ctypes.POINTER(wintypes.MSG), wintypes.HWND, wintypes.UINT,
                                  wintypes.UINT, wintypes.UINT)
    user32.DispatchMessageW.argtypes = (ctypes.POINTER(wintypes.MSG),)
    user32.DispatchMessageW.restype = wintypes.LPARAM
    lost_focus = False

    @callback_type
    def foreground_changed(_hook, _event, foreground, _object, _child, _thread, _time):
        nonlocal lost_focus
        if foreground != window:
            lost_focus = True

    def verify_foreground():
        # Windows queues foreground events for this thread. Drain them as well
        # as checking the current window so a brief switch still invalidates the run.
        message = wintypes.MSG()
        while user32.PeekMessageW(ctypes.byref(message), None, 0, 0, pm_remove):
            user32.DispatchMessageW(ctypes.byref(message))
        if lost_focus or user32.GetForegroundWindow() != window:
            raise RuntimeError("Browser Game lost Windows foreground focus")

    # Playwright emulates document focus, so the DOM listeners cannot rule out
    # a foreground transfer to a different application.
    hook = user32.SetWinEventHook(event_system_foreground, event_system_foreground, None,
                                 foreground_changed, 0, 0, winevent_outofcontext)
    if not hook:
        raise RuntimeError("Could not observe the Windows browser Game foreground window")
    try:
        verify_foreground()
        yield verify_foreground
    finally:
        user32.UnhookWinEvent(hook)


def browser_game(url, browser, game_id):
    page = browser.new_page(no_viewport=True)
    execution.install_peak_game_input(page, game_id)
    errors, workers = [], []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.on("worker", lambda worker: workers.append(worker.url))
    page.add_init_script("""
        const checkFocus = () => {
            if (window.amigaGameFpsArmed && !window.amigaGameFpsResult) {
                window.amigaGameFpsLostFocus = true;
            }
        };
        window.addEventListener('blur', checkFocus);
        document.addEventListener('visibilitychange', () => { if (document.hidden) checkFocus(); });
    """)
    try:
        foreground = watch_windows_foreground(browser, page) if sys.platform == "win32" else nullcontext()
        with foreground as verify_foreground:
            page.goto(url, timeout=execution.SAMPLE_TIMEOUT * 1000)
            if verify_foreground is None:
                page.bring_to_front()
            page.wait_for_function("window.amigaGameFpsResult || window.amigaGameFpsLostFocus || window.amigaGameFpsInput",
                                   polling=250, timeout=execution.SAMPLE_TIMEOUT * 1000)
            if verify_foreground is not None:
                verify_foreground()
        if page.evaluate("Boolean(window.amigaGameFpsLostFocus)"):
            raise RuntimeError("Browser Game lost focus")
        if page.evaluate("Boolean(window.amigaGameFpsInput)"):
            raise RuntimeError("Browser Game received input during the measurement")
        result = json.loads(page.evaluate("window.amigaGameFpsResult"))
        if result.get("error"):
            return result
        result["browser_device_scale_factor"] = execution.validate_browser_game(page, errors, workers)
        return result
    finally:
        page.close()

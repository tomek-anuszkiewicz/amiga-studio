"""Position FPS test windows without activating them."""

import ctypes
from ctypes import wintypes
import time


STARTUP_TIMEOUT = 10
SW_SHOWNOACTIVATE = 4
GWL_EXSTYLE = -20
WS_EX_LAYERED = 0x00080000
WS_EX_NOACTIVATE = 0x08000000
LWA_ALPHA = 2
HWND_BOTTOM = 1
SWP_KEEP_GEOMETRY_WITHOUT_ACTIVATION = 0x0001 | 0x0002 | 0x0010 | 0x0200


def wait_for_window_step(check, description):
    deadline = time.monotonic() + STARTUP_TIMEOUT
    while True:
        if value := check():
            return value
        if time.monotonic() >= deadline:
            raise RuntimeError(f"Timed out waiting for {description}.")
        time.sleep(0.05)


def windows_game_window(pid):
    user32 = ctypes.windll.user32
    callback_type = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    user32.EnumWindows.argtypes = (callback_type, wintypes.LPARAM)
    user32.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
    user32.IsWindowVisible.argtypes = (wintypes.HWND,)
    windows = []

    @callback_type
    def visible_window(handle, _):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(handle, ctypes.byref(owner))
        if owner.value == pid and user32.IsWindowVisible(handle):
            windows.append(handle)
            return False
        return True

    user32.EnumWindows(visible_window, 0)
    return next(iter(windows), None)


def place_at_bottom(window, *, redraw=False):
    user32 = ctypes.windll.user32
    user32.SetWindowPos.argtypes = (wintypes.HWND, wintypes.HWND, ctypes.c_int, ctypes.c_int,
                                    ctypes.c_int, ctypes.c_int, wintypes.UINT)
    flags = SWP_KEEP_GEOMETRY_WITHOUT_ACTIVATION
    if redraw:
        flags |= 0x0020  # SWP_FRAMECHANGED
    if not user32.SetWindowPos(window, HWND_BOTTOM, 0, 0, 0, 0, flags):
        raise RuntimeError("Could not place the Game window at the bottom of the window order.")


def reveal_browser_window(window):
    """Restore a minimized browser transparently, then reveal it at the bottom."""
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    user32.IsIconic.argtypes = (wintypes.HWND,)
    user32.GetWindowLongW.argtypes = (wintypes.HWND, ctypes.c_int)
    user32.GetWindowLongW.restype = wintypes.LONG
    user32.SetWindowLongW.argtypes = (wintypes.HWND, ctypes.c_int, wintypes.LONG)
    user32.SetWindowLongW.restype = wintypes.LONG
    user32.GetLayeredWindowAttributes.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD),
                                                 ctypes.POINTER(wintypes.BYTE), ctypes.POINTER(wintypes.DWORD))
    user32.SetLayeredWindowAttributes.argtypes = (wintypes.HWND, wintypes.DWORD, wintypes.BYTE, wintypes.DWORD)
    user32.ShowWindowAsync.argtypes = (wintypes.HWND, ctypes.c_int)

    if not user32.IsIconic(window):
        raise RuntimeError("Chromium did not create its Game window minimized.")
    style = user32.GetWindowLongW(window, GWL_EXSTYLE)
    key, opacity, flags = wintypes.DWORD(), wintypes.BYTE(), wintypes.DWORD()
    if style & WS_EX_LAYERED and not user32.GetLayeredWindowAttributes(
        window, ctypes.byref(key), ctypes.byref(opacity), ctypes.byref(flags),
    ):
        raise RuntimeError("Could not read the initial Game window opacity.")

    def set_style(value):
        ctypes.set_last_error(0)
        if not user32.SetWindowLongW(window, GWL_EXSTYLE, value) and ctypes.get_last_error():
            raise RuntimeError("Could not change the Game window style during background launch.")

    set_style(style | WS_EX_LAYERED | WS_EX_NOACTIVATE)
    if not user32.SetLayeredWindowAttributes(window, 0, 0, LWA_ALPHA):
        raise RuntimeError("Could not mask the Game window before moving it.")
    user32.ShowWindowAsync(window, SW_SHOWNOACTIVATE)
    wait_for_window_step(lambda: not user32.IsIconic(window), "the browser Game window to restore")
    place_at_bottom(window)
    if style & WS_EX_LAYERED and not user32.SetLayeredWindowAttributes(window, key.value, opacity.value, flags.value):
        raise RuntimeError("Could not restore the initial Game window opacity.")
    set_style(style)
    place_at_bottom(window, redraw=True)

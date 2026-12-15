"""Run one native Player against a fresh Disk Patrol library."""

from contextlib import contextmanager
import csv
import hashlib
import json
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from native_support import ROOT, build_native, evidence_directory


def reject_running_player():
    listing = subprocess.run(
        ["tasklist", "/FI", "IMAGENAME eq amiga-studio.exe", "/FO", "CSV", "/NH"],
        capture_output=True, text=True, errors="replace", timeout=10, check=True,
    )
    if any(row and row[0].lower() == "amiga-studio.exe"
           for row in csv.reader(listing.stdout.splitlines())):
        raise RuntimeError("Close every Amiga Studio or Player instance before running this case")


@contextmanager
def exclusive_run():
    import win32event

    mutex = win32event.CreateMutex(None, False, r"Local\AmigaNativePlayerInputTest")
    try:
        acquired = win32event.WaitForSingleObject(mutex, 0)
        if acquired not in (win32event.WAIT_OBJECT_0, win32event.WAIT_ABANDONED):
            raise RuntimeError("The Player Right Arrow test is already running")
        try:
            reject_running_player()
            yield
        finally:
            win32event.ReleaseMutex(mutex)
    finally:
        mutex.Close()


def ordinary_storage():
    from ctypes import byref, c_wchar_p, windll
    from comtypes import GUID

    folder = GUID("{3EB685DB-65F9-4CF6-A03A-E3EF65729F3D}")
    path = c_wchar_p()
    try:
        if windll.shell32.SHGetKnownFolderPath(byref(folder), 0x4000, None, byref(path)):
            raise RuntimeError("Could not resolve the Windows Roaming AppData known folder")
        return Path(path.value) / "amiga-studio" / "data"
    finally:
        windll.ole32.CoTaskMemFree(path)


def storage_snapshot(path):
    try:
        entry = path.lstat()
    except FileNotFoundError:
        return None
    if entry.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        raise RuntimeError("Player storage contains a reparse point")
    if stat.S_ISDIR(entry.st_mode):
        return {child.name: storage_snapshot(child) for child in path.iterdir()}
    if not stat.S_ISREG(entry.st_mode):
        raise RuntimeError("Player storage contains a special file")
    with path.open("rb") as stream:
        return entry.st_mtime_ns, hashlib.file_digest(stream, "sha256").digest()


def wait_until(description, seconds, observe):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        result = observe()
        if result is not None:
            return result
        time.sleep(0.06)
    raise TimeoutError(description)


def windows_for_process(pid):
    import win32gui
    import win32process

    handles = []

    def inspect(hwnd, _):
        if win32gui.IsWindowVisible(hwnd) and win32process.GetWindowThreadProcessId(hwnd)[1] == pid:
            handles.append(hwnd)

    win32gui.EnumWindows(inspect, None)
    return handles


def folder_picker_window(pid):
    import win32gui

    return next((hwnd for hwnd in windows_for_process(pid)
                 if win32gui.GetClassName(hwnd) == "#32770"), None)


def player_window(pid):
    import win32gui

    return next((hwnd for hwnd in windows_for_process(pid)
                 if win32gui.GetWindowText(hwnd) == "Amiga 500 Developer Studio"), None)


def foreground(hwnd, window_name="Player"):
    import win32gui

    if win32gui.GetForegroundWindow() != hwnd:
        raise RuntimeError(f"{window_name} lost foreground focus")


def set_right_arrow(pressed):
    import ctypes
    from ctypes import wintypes

    class KeyboardInput(ctypes.Structure):
        _fields_ = [("key", wintypes.WORD), ("scan", wintypes.WORD),
                    ("flags", wintypes.DWORD), ("time", wintypes.DWORD),
                    ("extra_info", ctypes.c_size_t)]

    class MouseInput(ctypes.Structure):
        _fields_ = [("x", wintypes.LONG), ("y", wintypes.LONG), ("data", wintypes.DWORD),
                    ("flags", wintypes.DWORD), ("time", wintypes.DWORD),
                    ("extra_info", ctypes.c_size_t)]

    class InputData(ctypes.Union):
        _fields_ = [("keyboard", KeyboardInput), ("mouse", MouseInput)]

    class Input(ctypes.Structure):
        _fields_ = [("kind", wintypes.DWORD), ("data", InputData)]

    # KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY, with KEYEVENTF_KEYUP on release.
    flags = 0x0008 | 0x0001 | (0 if pressed else 0x0002)
    event = Input(1, InputData(keyboard=KeyboardInput(0, 0x4D, flags, 0, 0)))
    if ctypes.windll.user32.SendInput(1, ctypes.byref(event), ctypes.sizeof(event)) != 1:
        state = "down" if pressed else "up"
        raise RuntimeError(f"Windows SendInput did not accept Right Arrow key-{state}")


class Player:
    def __init__(self, process):
        from pywinauto import Desktop

        self.process = process
        self.desktop = Desktop(backend="uia")

        def main_window():
            if process.poll() is not None:
                raise RuntimeError(f"Player exited during launch with status {process.returncode}")
            return player_window(process.pid)

        self.hwnd = wait_until("Player did not open its visible window", 20, main_window)
        self.window = self.desktop.window(handle=self.hwnd)
        self.window.set_focus()
        foreground(self.hwnd)

    def click(self, label, *, control_type=None):
        from pywinauto import findwindows

        def control():
            foreground(self.hwnd)
            try:
                return next((item for item in self.window.descendants(title=label, control_type=control_type)
                             if item.is_enabled() and item.is_visible()), None)
            except findwindows.ElementNotFoundError:
                return None

        item = wait_until(f"Could not find enabled Player control {label!r}", 12, control)
        foreground(self.hwnd)
        item.click_input()

    def launch_game(self, library):
        import win32api
        import win32con
        import win32gui
        from pywinauto.keyboard import send_keys

        self.click("Configurations")
        self.click("Choose library directory...")

        picker = wait_until("Library folder picker did not open", 12,
                            lambda: folder_picker_window(self.process.pid))
        dialog = self.desktop.window(handle=picker)
        # The native folder-name edit is a direct dialog control with ID 1152.
        edit = dialog.child_window(control_type="Edit", auto_id="1152").wait("ready", timeout=10)
        foreground(picker, "Library folder picker")
        edit.set_focus()
        foreground(picker, "Library folder picker")
        if not edit.has_keyboard_focus():
            raise RuntimeError("Library folder name field did not receive keyboard focus")

        # Type through the edit so the shell processes the change before confirmation.
        path_keys = "".join(f"{{{char}}}" if char in "+^%~(){}" else char for char in str(library))
        send_keys("^a" + path_keys, with_spaces=True, pause=0.01)
        if edit.get_value() != str(library):
            raise RuntimeError("The folder picker did not receive the copied Library path")
        select_folder = dialog.child_window(control_type="Button", auto_id=str(win32con.IDOK)).wait(
            "ready", timeout=10)
        foreground(picker, "Library folder picker")
        select_folder.click_input()

        def picker_closed():
            if not win32gui.IsWindow(picker) and win32gui.GetForegroundWindow() == self.hwnd:
                return True

        wait_until("Library folder picker did not return focus to Player", 12, picker_closed)
        self.click("Save")
        self.click("Library")
        self.click("Disk Patrol")
        self.click("Start game")
        self.click("Image scale", control_type="ComboBox")
        self.click("1x")
        # Leave tooltips and the cursor outside the picture.
        foreground(self.hwnd)
        win32api.SetCursorPos(win32gui.ClientToScreen(self.hwnd, (2, 2)))

    def capture(self, box=None):
        from PIL import ImageGrab
        import win32gui

        foreground(self.hwnd)
        _, _, width, height = win32gui.GetClientRect(self.hwnd)
        left, top = win32gui.ClientToScreen(self.hwnd, (0, 0))
        client = (left, top, left + width, top + height)
        if box is None:
            box = client
        x1, y1, x2, y2 = box
        if not (left <= x1 < x2 <= client[2] and top <= y1 < y2 <= client[3]):
            raise RuntimeError("Game picture is no longer within the Player window")
        for x in (x1, (x1 + x2) // 2, x2 - 1):
            for y in (y1, (y1 + y2) // 2, y2 - 1):
                if win32gui.WindowFromPoint((x, y)) != self.hwnd:
                    raise RuntimeError("Player capture area is obstructed or outside the desktop")
        image = ImageGrab.grab(bbox=box, all_screens=True)
        foreground(self.hwnd)
        return image, client


def color_mask(image, colors):
    from PIL import Image, ImageChops

    channels = image.convert("RGB").split()
    mask = Image.new("L", image.size)
    for color in colors:
        red, green, blue = (channel.point([255 if index == value else 0 for index in range(256)])
                            for channel, value in zip(channels, color))
        match = ImageChops.darker(ImageChops.darker(red, green), blue)
        mask = ImageChops.lighter(mask, match)
    return mask


SHIP = ((255, 204, 85), (221, 102, 51))
SCENERY = ((17, 34, 68), (17, 34, 85), (17, 51, 119), (17, 68, 136), (17, 68, 153))


def ship_body_bounds(image):
    mask = color_mask(image, SHIP)
    bounds = mask.getbbox()
    if bounds is None:
        return None
    _, top, _, _ = bounds
    # Disk Patrol's first orange pixels are on sprite row 3, and animation
    # writes exhaust rows 10 and 11. Progressive video doubles each row.
    body = mask.crop((0, top, mask.width, top + (10 - 3) * 2))
    left, first, right, bottom = body.getbbox()
    return left, top + first, right, top + bottom


def find_game_picture(player):
    image, client = player.capture()
    picture = color_mask(image, SCENERY).getbbox()
    if picture is None:
        return None
    left, top, right, bottom = picture
    if right - left < 320 or bottom - top < 224:
        return None
    corners = ((left + 2, top + 2), (right - 3, top + 2),
               (left + 2, bottom - 3), (right - 3, bottom - 3))
    if not all(image.getpixel(point) in SCENERY for point in corners):
        return None
    if any(color_mask(image.crop(picture), (color,)).getbbox() is None for color in SHIP):
        return None
    return (client[0] + left, client[1] + top, client[0] + right, client[1] + bottom), client


def check_movement(player, directory, status):
    from ctypes import windll

    box, client = wait_until("Disk Patrol picture and orange ship did not appear", 30,
                             lambda: find_game_picture(player))

    def observe():
        image, current_client = player.capture(box)
        if current_client != client:
            raise RuntimeError("Player window moved or changed size during capture")
        bounds = ship_body_bounds(image)
        if bounds is None:
            raise AssertionError("The orange ship body disappeared from the game picture")
        return image, bounds

    baseline, origin = observe()
    baseline.save(directory / "idle.png")
    status["idle_body"] = list(origin)
    first_background = baseline.getpixel((2, 2))

    def idle_frame():
        image, body = observe()
        if body != origin:
            raise AssertionError("Ship body moved during idle capture")
        if image.getpixel((2, 2)) != first_background:
            return image
        return None

    wait_until("Disk Patrol scenery did not change at idle", 5, idle_frame).save(directory / "idle-animated.png")
    foreground(player.hwnd)
    if windll.user32.GetAsyncKeyState(0x27) & 0x8000:
        raise RuntimeError("Right Arrow was already held before the test")
    try:
        set_right_arrow(True)

        def moved_right():
            image, body = observe()
            status["held_body"] = list(body)
            if body[1] != origin[1] or body[3] != origin[3]:
                image.save(directory / "unexpected-movement.png")
                raise AssertionError("Ship body changed vertical position while holding Right Arrow")
            if body[0] < origin[0]:
                image.save(directory / "unexpected-movement.png")
                raise AssertionError("Ship body moved left while holding Right Arrow")
            if body[0] - origin[0] >= 4 and body[2] - origin[2] == body[0] - origin[0]:
                return image
            return None

        wait_until("Ship body did not move right while holding Right Arrow", 3, moved_right).save(
            directory / "right-held.png")
    finally:
        set_right_arrow(False)
        wait_until("Windows still reports Right Arrow as held after key-up", 2,
                   lambda: True if not windll.user32.GetAsyncKeyState(0x27) & 0x8000 else None)
        status["key_released"] = True


def close_player(process, hwnd):
    import win32con
    import win32gui

    if process.poll() is not None:
        raise RuntimeError(f"Player exited before cleanup with status {process.returncode}")
    try:
        picker = folder_picker_window(process.pid)
        if picker is not None:
            # Closing the Player must wait until the modal picker has returned.
            win32gui.PostMessage(picker, win32con.WM_COMMAND, win32con.IDCANCEL, 0)
            wait_until("Library folder picker did not close during cleanup", 5,
                       lambda: True if not win32gui.IsWindow(picker) else None)
        # Game replaces the startup window title when it launches.
        if hwnd is None:
            hwnd = player_window(process.pid)
        if hwnd not in windows_for_process(process.pid):
            raise RuntimeError("Could not find the Player window for normal close")
        win32gui.PostMessage(hwnd, win32con.WM_SYSCOMMAND, win32con.SC_CLOSE, 0)
        if process.wait(timeout=10) != 0:
            raise RuntimeError(f"Player did not close normally: status {process.returncode}")
    finally:
        if process.poll() is None:
            process.kill()
            process.wait(timeout=5)


def check_profile_library(profile, library, directory):
    settings = (profile / "app.ron").read_text(encoding="utf-8")
    # The settings entry stores a RON record inside a RON string.
    # The generated path suffix distinguishes this Library from every other run.
    library_suffix = str(library.relative_to(directory.parent)).replace("\\", r"\\\\")
    if not any(
        line.lstrip().startswith('"native_player_settings":')
        and "root:Some(" in line
        and library_suffix in line
        for line in settings.splitlines()
    ):
        raise AssertionError("The Player did not persist the copied Library in the test profile")


def run_profiled_player(executable, directory, status):
    ordinary = ordinary_storage()
    before = storage_snapshot(ordinary)
    status["settings_initially_present"] = before is not None
    try:
        with tempfile.TemporaryDirectory(prefix="run-", dir=directory) as workspace:
            profile = Path(workspace) / "profile"
            library = Path(workspace) / "library"
            shutil.copytree(ROOT / "tests/browser_demo/library", library)
            reject_running_player()
            process = subprocess.Popen([executable, "--game", "--profile-dir", profile], cwd=ROOT,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            hwnd = None
            try:
                player = Player(process)
                hwnd = player.hwnd
                player.launch_game(library)
                check_movement(player, directory, status)
            finally:
                close_player(process, hwnd)
                status["player_closed"] = True
            check_profile_library(profile, library, directory)
            status["profile_library_saved"] = True
    finally:
        if storage_snapshot(ordinary) != before:
            raise RuntimeError("Ordinary Player settings differ after the test")
        status["ordinary_settings_unchanged"] = True


def main():
    if sys.platform != "win32":
        raise RuntimeError("This case requires the Windows desktop")
    # Check dependencies before launching the Player.
    from PIL import ImageGrab
    from pywinauto import Desktop
    import win32gui

    with exclusive_run():
        executable = build_native(features=())
        directory = evidence_directory("native-input-01")
        status = {}
        try:
            run_profiled_player(executable, directory, status)
        finally:
            (directory / "observations.json").write_text(json.dumps(status, indent=2) + "\n", encoding="utf-8")
    print("Disk Patrol ship stayed still at idle and moved right while Right Arrow was held")


if __name__ == "__main__":
    main()

"""Inspect the Windows export and copy required MinGW runtime libraries."""

from pathlib import Path
import re
import shutil
import subprocess
import sys


COMPILER = "x86_64-w64-mingw32-gcc-posix"
OBJDUMP = "x86_64-w64-mingw32-objdump"
MINGW_RUNTIME = {"libgcc_s_seh-1.dll", "libstdc++-6.dll", "libwinpthread-1.dll"}
WINDOWS_DLLS = {
    "advapi32.dll",
    "bcrypt.dll",
    "bcryptprimitives.dll",
    "combase.dll",
    "comctl32.dll",
    "comdlg32.dll",
    "crypt32.dll",
    "d3d11.dll",
    "d3d12.dll",
    "d3dcompiler_47.dll",
    "dbghelp.dll",
    "dcomp.dll",
    "dinput8.dll",
    "dwmapi.dll",
    "dxgi.dll",
    "gdi32.dll",
    "hid.dll",
    "imm32.dll",
    "kernel32.dll",
    "msvcp_win.dll",
    "msvcrt.dll",
    "ntdll.dll",
    "ole32.dll",
    "oleaut32.dll",
    "opengl32.dll",
    "powrprof.dll",
    "propsys.dll",
    "rpcrt4.dll",
    "secur32.dll",
    "setupapi.dll",
    "shell32.dll",
    "shlwapi.dll",
    "ucrtbase.dll",
    "uiautomationcore.dll",
    "user32.dll",
    "userenv.dll",
    "uxtheme.dll",
    "version.dll",
    "winmm.dll",
    "ws2_32.dll",
    "xinput1_4.dll",
}


def inspect_pe(binary):
    headers = subprocess.check_output([OBJDUMP, "-f", "-p", binary], text=True)
    if "file format pei-x86-64" not in headers:
        raise ValueError(f"{binary.name} is not an x64 PE file")
    imports = sorted(set(re.findall(r"^\s*DLL Name:\s+(\S+)", headers, re.MULTILINE)))
    print(f"{binary.name} imports {', '.join(imports)}", flush=True)
    return headers, [name.lower() for name in imports]


def package(executable):
    headers, imports = inspect_pe(executable)
    reserve = re.search(r"^SizeOfStackReserve\s+([0-9a-f]+)", headers, re.MULTILINE)
    if reserve is None or int(reserve[1], 16) != 0x800000:
        raise ValueError(f"{executable.name} needs an 8 MiB stack reserve")
    print(f"{executable.name} stack reserve 0x{int(reserve[1], 16):x}", flush=True)

    pending = set(imports)
    inspected = set()
    while pending:
        name = pending.pop()
        inspected.add(name)
        if name in WINDOWS_DLLS or name.startswith(("api-ms-win-", "ext-ms-win-")):
            continue
        if name not in MINGW_RUNTIME:
            raise ValueError(f"Unclassified Windows import {name}")
        source = Path(
            subprocess.check_output([COMPILER, f"-print-file-name={name}"], text=True).strip()
        )
        if not source.is_absolute() or not source.is_file():
            raise ValueError(f"MinGW runtime {name} is unavailable")
        _, dependencies = inspect_pe(source)
        shutil.copyfile(source, executable.with_name(name))
        pending.update(set(dependencies) - inspected)


if __name__ == "__main__":
    try:
        package(Path(sys.argv[1]))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))

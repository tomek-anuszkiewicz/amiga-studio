"""Serialize producers of a reusable application build."""

from contextlib import contextmanager
import errno
import os
from pathlib import Path
import time


@contextmanager
def application_build_lock(path: Path, timeout: float = 600):
    """Keep the operating-system lock for the lifetime of the open file."""
    if os.name == "nt":
        import msvcrt
    else:
        import fcntl

    with path.open("a+b") as stream:
        deadline = time.monotonic() + timeout
        while True:
            try:
                if os.name == "nt":
                    stream.seek(0)
                    msvcrt.locking(stream.fileno(), msvcrt.LK_NBLCK, 1)
                else:
                    fcntl.flock(stream.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except OSError as error:
                if error.errno not in (errno.EACCES, errno.EAGAIN):
                    raise
                if time.monotonic() >= deadline:
                    raise ValueError(f"Timed out waiting for the application build lock at {path}.") from error
                time.sleep(0.05)
        yield

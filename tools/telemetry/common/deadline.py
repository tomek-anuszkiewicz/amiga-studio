"""Keep a bounded deadline across the host and Receiver."""

from dataclasses import dataclass
import time

from common.registration import CaptureError


@dataclass(frozen=True)
class Deadline:
    expires_ns: int

    @classmethod
    def start(cls, seconds):
        return cls(time.time_ns() + seconds * 1_000_000_000)

    def remaining(self, stage):
        seconds = (self.expires_ns - time.time_ns()) / 1_000_000_000
        if seconds <= 0:
            raise CaptureError(f"{stage}: the original startup deadline expired.")
        return seconds

    def pause(self, stage, delay):
        time.sleep(min(delay, self.remaining(stage)))

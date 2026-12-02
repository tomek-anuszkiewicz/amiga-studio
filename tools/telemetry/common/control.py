"""Share the registration protocol and capture mutation claim."""

from contextlib import contextmanager
import hmac
import json
import re
from urllib.request import ProxyHandler, Request, build_opener

from common.registration import CaptureError


UPSTREAM = "http://collector:4318"
ENDPOINT = "/control/v1/registration"
MAX_BODY = 8192
IDENTITY = ("project_id", "compose_project", "config_id", "instance_id")
HTTP = build_opener(ProxyHandler({}))


def control_key(collector, exporter):
    if not all(isinstance(token, str) and re.fullmatch(r"[0-9a-f]{64}", token)
               for token in (collector, exporter)) or collector == exporter:
        raise CaptureError("Capture control requires distinct private installation credentials.")
    return hmac.digest(bytes.fromhex(collector),
                       b"amiga.capture.registration.v1\0" + bytes.fromhex(exporter), "sha256")


def authorization(key, body):
    return b"HMAC-SHA256 " + hmac.digest(key, body, "sha256").hex().encode("ascii")


@contextmanager
def mutation_claim(project, *, control=None):
    # Atomic directory creation coordinates Windows hosts and Linux bind mounts.
    # Their native advisory file locks do not share a lock namespace.
    path = (project.control if control is None else control) / "control-mutation"
    project.require_ignored(path)
    try:
        path.mkdir()
    except FileExistsError as error:
        raise ControlBusy("Capture control is busy. Check the selected maintenance operation.") from error
    try:
        yield
    finally:
        path.rmdir()


class ControlBusy(CaptureError):
    pass


def query(url: str, data: dict | None = None, token: str | None = None, timeout=2):
    headers = {"Content-Type": "application/json"}
    if token is not None:
        headers["Authorization"] = f"Bearer {token}"
    body = json.dumps(data).encode("utf-8") if data is not None else None
    with HTTP.open(Request(url, data=body, headers=headers), timeout=timeout) as response:
        return json.load(response)

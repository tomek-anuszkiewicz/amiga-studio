"""Send host requests to the installed loopback Receiver."""

from http.client import HTTPConnection, HTTPException
import json

from common.control import ENDPOINT, MAX_BODY, authorization, query
from common.registration import CaptureError


def status(number, timeout=2):
    return query(f"http://127.0.0.1:{number}/status", timeout=timeout)


def send_registration(port, key, request, deadline):
    stage = "Execution registration"
    body = json.dumps(request, separators=(",", ":")).encode("utf-8")
    connection = HTTPConnection("127.0.0.1", port, timeout=deadline.remaining(stage))
    try:
        connection.request("POST", ENDPOINT, body, {
            "Content-Type": "application/json", "Authorization": authorization(key, body).decode("ascii"),
        })
        response = connection.getresponse()
        raw = response.read(MAX_BODY + 1)
        result = json.loads(raw) if len(raw) <= MAX_BODY else None
        if not isinstance(result, dict):
            raise ValueError("Invalid capture receipt.")
    except (HTTPException, OSError, ValueError) as error:
        raise CaptureError(f"{stage}: no verified control reply. Inspect the selected registration before retrying.") from error
    finally:
        connection.close()
    if response.status != 200:
        raise CaptureError(f"{stage} (HTTP {response.status}): {result.get('error', 'Capture control refused the request.')}")
    if (result.get("action"), result.get("task_id"), result.get("execution_id")) != (
        request["action"], request["task"], request["execution"]
    ):
        raise CaptureError(f"{stage}: the control receipt identifies a different registration.")
    return result

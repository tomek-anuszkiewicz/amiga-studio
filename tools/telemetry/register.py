"""Register a Codex thread, verify its registration and close its range."""

import argparse
from datetime import UTC, datetime
from http.client import HTTPException
import json
import os
from pathlib import Path
import sys
from urllib.error import HTTPError

from common.control import IDENTITY, control_key
from common.deadline import Deadline
from common.registration import CaptureError, read_json, register, thread_id, timestamp, utc
from compose_service import ComposeService, saved_settings, write_authority
from confirmation import DEFAULT_WAIT_SECONDS, STARTUP_SECONDS, confirm
from control import send_registration, status
from registry import Project


def default_codex_home():
    return Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex")


def verify_registration(project, path, task, execution, thread):
    try:
        project.require_ignored(path)
        data = read_json(path)
        if not isinstance(data, dict) or type(data.get("schema_version")) is not int or data["schema_version"] != 1:
            raise CaptureError("Invalid registration schema.")
        if (data["task_id"], data["execution_id"], data["root_thread_id"]) != (task, execution, thread):
            raise CaptureError("The registration does not match the requested task, execution and initiating thread.")
        common = data["git_common_dir"]
        if not isinstance(common, str) or not project.matches_common(common):
            raise CaptureError("The registration belongs to a different Git repository.")
        if data["end_utc"] is not None or data["otel"] is not True or "pending_after_turn_id" in data:
            raise CaptureError("An active, open OTLP registration is required.")
        start = data["start_utc"]
        timestamp(start)
        threads = data["threads"]
        if not isinstance(threads, list) or any(not isinstance(entry, dict) for entry in threads):
            raise CaptureError("Invalid registration thread list.")
        selected = [entry for entry in threads if entry["id"] == thread]
        if len(selected) != 1 or selected[0]["start_utc"] != start or selected[0]["end_utc"] is not None:
            raise CaptureError("The registration has no matching open range for the initiating thread.")
    except (OSError, KeyError, OverflowError, ValueError) as error:
        raise CaptureError(f"Cannot verify registration {path}: {error}") from error
    return {
        "status": "registered", "task_id": task, "execution_id": execution, "thread_id": thread,
        "boundary_utc": start, "registration": path.relative_to(project.primary).as_posix(),
        "registration_path": str(path),
    }


def port(value):
    number = int(value)
    if not 1024 <= number <= 65535:
        raise argparse.ArgumentTypeError("Select a port between 1024 and 65535.")
    return number


def wait_seconds(value):
    number = int(value)
    if not 0 <= number <= STARTUP_SECONDS:
        raise argparse.ArgumentTypeError(f"Select a wait from 0 to {STARTUP_SECONDS} seconds.")
    return number


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    for action in ("provision", "start", "verify", "confirm", "include", "stop", "status"):
        command = commands.add_parser(action)
        command.add_argument("--project", required=True, type=Path, help="Primary checkout root.")
        if action not in ("provision", "status"):
            command.add_argument("--task", required=True)
            command.add_argument("--execution", required=True)
        if action in ("include", "stop"):
            command.add_argument("--at", help="Selected time in ISO 8601 with offset. Defaults to current UTC.")
        if action == "stop":
            command.add_argument("--legacy-installed", action="store_true",
                                 help="Close an interval before the first REST-control cutover.")
        if action in ("start", "include", "stop"):
            command.add_argument("--turn-id", type=thread_id, help="Observed turn at the selected boundary.")
        if action in ("provision", "start", "status"):
            command.add_argument("--port", type=port, help="Receiver's host port. Defaults to 4318 at provision.")
        if action == "start":
            command.add_argument("--at", help="Historical boundary for a selected evidence archive.")
            command.add_argument("--otel", action="store_true", help="Register with the installed Receiver over HTTP.")
        if action == "provision":
            command.add_argument("--collector-image", help="Override the pinned Collector at initial provision.")
        if action == "start":
            command.add_argument("--collector-image", help="If supplied, must match the saved Collector image.")
        if action in ("provision", "start"):
            command.add_argument("--codex-home", type=Path, help="Defaults to the service's saved Codex home if any.")
        if action == "confirm":
            command.add_argument("--wait-seconds", type=wait_seconds, default=DEFAULT_WAIT_SECONDS)
    return parser.parse_args()


def receiver_status(service):
    endpoint = f"http://127.0.0.1:{service.port}/status"
    timeout = min(10, service.deadline.remaining("Receiver status"))
    try:
        health = status(service.port, timeout=timeout)
    except HTTPError as error:
        return {"ready": False, "error": f"Receiver status at {endpoint} returned HTTP {error.code}."}
    except (OSError, HTTPException) as error:
        return {"ready": False, "error": f"Receiver status at {endpoint} is unavailable. {error}"}
    except ValueError as error:
        raise CaptureError(f"Receiver identity: {endpoint} did not return Receiver status.") from error
    service.validate_status(health)
    instance = health.get("instance_id")
    if service.has_control and (health.get("control_version") != 1 or not isinstance(instance, str) or not instance):
        raise CaptureError("The verified installed Receiver did not advertise registration control.")
    return health


def installation_status(service, args):
    published = ComposeService(service.project, args, service.deadline, revision="upgrade")
    return {
        **receiver_status(service),
        "project_id": service.project.identity, "compose_project": service.name, "port": service.port,
        "saved_config_id": service.config_id, "published_config_id": published.config_id,
        "control": "http" if service.has_control else "legacy",
        "open_registrations": [
            {"task_id": record["task_id"], "execution_id": record["execution_id"],
             "root_thread_id": record["root_thread_id"]}
            for _, record in service.project.registrations() if record["end_utc"] is None
        ],
    }


def host_request(args):
    deadline = Deadline.start(STARTUP_SECONDS)
    cwd = Path.cwd()
    project = Project(args.project, cwd)
    action = args.action
    if action == "status":
        installed = ComposeService(project, args, deadline, revision="saved")
        return installation_status(installed, args)
    if action == "verify":
        thread = thread_id(os.environ.get("CODEX_THREAD_ID"))
        path = project.registration_path(args.task, args.execution)
        return verify_registration(project, path, args.task, args.execution, thread)
    project.prepare()
    if action == "provision":
        with project.launcher_lock(timeout=min(30, deadline.remaining("Compose preparation"))):
            if args.codex_home is None and saved_settings(project) is None:
                args.codex_home = default_codex_home()
            return ComposeService(project, args, deadline).ensure(cwd, status)
    thread = thread_id(os.environ.get("CODEX_THREAD_ID"))
    path = project.registration_path(args.task, args.execution)
    if action == "confirm":
        return confirm(project, path, thread, args.wait_seconds, Deadline)
    use_otel = action == "start" and args.otel
    legacy = getattr(args, "legacy_installed", False)
    at, turn = args.at, args.turn_id
    with project.launcher_lock(timeout=min(30, deadline.remaining("Execution registration"))):
        saved = saved_settings(project)
        if saved is None:
            if legacy:
                raise CaptureError("There is no verified pre-REST installation to close.")
            if use_otel:
                raise CaptureError("Receiver installation: no service is provisioned for the primary checkout.")
            return register(project, args, thread, deadline=deadline)
        service = ComposeService(project, args, deadline, revision="saved")
        if legacy:
            if service.has_control:
                raise CaptureError("This installed revision supports HTTP control. Use stop without --legacy-installed.")
            service.wait_engine()
            health = service.healthy(service.containers(), status)
            if not health:
                raise CaptureError("Receiver and Collector readiness: both installed services are required. "
                                   "Start the installed containers in Docker before retrying.")
            return service.legacy_stop(health["containers"]["receiver"], {
                "arguments": {"task": args.task, "execution": args.execution, "action": action,
                              "at": at, "turn_id": turn},
                "thread": thread, "verify_rollout": False, "startup": None,
                "deadline_ns": deadline.expires_ns, "host_utc": utc(datetime.now(UTC)),
            })
        if not service.has_control:
            raise CaptureError("The verified installed revision predates REST control. See the first-cutover procedure.")
        health = receiver_status(service)
        if not health["ready"]:
            raise CaptureError(health["error"])
        if use_otel or action == "include":
            write_authority(project, service.authority, service.codex_home, cwd)
        key = control_key(service.settings["token"], service.settings["client_token"])
    # Keep the host launcher unlocked during HTTP. The installed receiver must
    # claim the shared mutation boundary itself, including for direct requests.
    report = send_registration(service.port, key, {
        **{field: health[field] for field in IDENTITY},
        "action": action, "task": args.task, "execution": args.execution, "thread": thread,
        "at": at, "turn_id": turn, "after_turn": None, "otel": use_otel,
        "deadline_ns": deadline.expires_ns,
    }, deadline)
    if use_otel:
        verified = verify_registration(project, path, args.task, args.execution, thread)
        if any(report.get(field) != verified[field] for field in ("registration", "thread_id", "boundary_utc")):
            raise CaptureError(f"The Receiver receipt does not match registration {path}.")
        report.update(verified)
        report["receiver"] = health
        report["endpoint"] = f"http://127.0.0.1:{service.port}"
    return report


def main():
    try:
        report = host_request(arguments())
    except (OSError, KeyError, ValueError) as error:
        print(str(error), file=sys.stderr)
        return 1
    print(json.dumps(report, indent=2))
    if report.get("ready") is False:
        return 1
    return 3 if report.get("status") == "pending" else 0


if __name__ == "__main__":
    sys.exit(main())

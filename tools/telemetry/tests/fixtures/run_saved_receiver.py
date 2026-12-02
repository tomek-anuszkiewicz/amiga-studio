"""Adapt container mounts and the Collector transport for a saved Receiver process."""

from http.server import HTTPServer
from importlib import import_module
import os
from pathlib import Path
import runpy
import sys


receiver_module, project, ready_path = sys.argv[1:]
mounts = import_module("receiver.project" if receiver_module == "receiver.receiver" else "compose_service")
control = import_module("common.control" if receiver_module == "receiver.receiver" else "control")
mounts.MOUNTED_PROJECT = Path(project)
mounts.MOUNTED_HOME = Path(os.environ["CAPTURE_SESSIONS"]).parent
mounts.MOUNTED_AUTHORITY = Path(os.environ["CAPTURE_AUTHORITY"])
mounts.MOUNTED_RECEIVER_STATE = Path(os.environ["CAPTURE_RECEIVER_STATE"])
mounts.MOUNTED_COLLECTOR_OUTPUT = Path(os.environ["CAPTURE_COLLECTOR_OUTPUT"])
if receiver_module == "receiver":
    import_module("register").MOUNTED_HOME = mounts.MOUNTED_HOME

# These tests use the status probes and registration control. The separate
# admission tests exercise forwarding Collector bytes through the spool.
control.query = lambda *_args, **_kwargs: {}
bind = HTTPServer.server_bind
activate = HTTPServer.server_activate


def bind_loopback(server):
    server.server_address = ("127.0.0.1", 0)
    bind(server)


def activate_loopback(server):
    activate(server)
    path = Path(ready_path)
    temporary = path.with_suffix(".tmp")
    temporary.write_text(str(server.server_port), encoding="utf-8")
    temporary.replace(path)


HTTPServer.server_bind = bind_loopback
HTTPServer.server_activate = activate_loopback
runpy.run_module(receiver_module, run_name="__main__")

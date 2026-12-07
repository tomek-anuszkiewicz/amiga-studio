"""Provide isolated inputs for dependency update tests."""

from contextlib import contextmanager
from http.server import ThreadingHTTPServer
from io import StringIO
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from threading import Thread
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from dependency_updates.common import Probes, Report


def rendered(area):
    out = StringIO()
    Report(out).write_area(area)
    return out.getvalue()


@contextmanager
def serve_http(handler):
    with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        thread = Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05})
        thread.start()
        try:
            with patch.dict(os.environ, {"no_proxy": "127.0.0.1"}):
                yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


class UpdateFixture(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory())) / "workspace"
        self.root.mkdir()
        self.probe = Probes(self.root)
        self.tracked = set()

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        self.tracked.add(name)
        return path

    def write_json(self, name, data):
        return self.write(name, json.dumps(data))

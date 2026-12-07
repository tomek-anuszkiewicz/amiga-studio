"""Check HTTP deadlines, error reporting and cached responses through dependency probes."""

from http.server import BaseHTTPRequestHandler
from pathlib import Path
import sys
from threading import Event
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from dependency_updates import common
from dependency_updates.common import ProbeError
from dependency_update_fixtures import UpdateFixture, serve_http


class HttpFetchTests(UpdateFixture):
    def test_http_probe_limits_total_time_when_body_keeps_arriving(self):
        sent = Event()
        stop = Event()

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                if self.path == "/redirect":
                    self.send_response(302)
                    self.send_header("Location", "/slow")
                    self.end_headers()
                    return
                self.send_response(200)
                self.send_header("Content-Length", "12")
                self.end_headers()
                try:
                    for index in range(12):
                        self.wfile.write(b"a")
                        if index == 1:
                            sent.set()
                        if stop.wait(0.2):
                            return
                except OSError:
                    pass

            def log_message(self, *_args):
                pass

        with serve_http(Handler) as url:
            try:
                with patch.object(common, "HTTP_DEADLINE", 1.2, create=True):
                    with self.assertRaisesRegex(ProbeError, "timed out"):
                        self.probe.http(f"{url}/redirect", "text/plain")
                self.assertTrue(sent.is_set(), "the redirected response must start before the deadline")
            finally:
                stop.set()

    def test_http_probe_caches_successes_and_reports_only_safe_http_error_details(self):
        requests = []

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                requests.append((self.path, self.headers["Accept"]))
                if self.path == "/releases":
                    self.send_response(200)
                    self.end_headers()
                    self.wfile.write(b'{"version": "1.2.3"}')
                else:
                    self.send_error(503, "fixture-password")

            def log_message(self, *_args):
                pass

        with serve_http(Handler) as url:
            for _ in range(2):
                self.assertEqual(self.probe.http(f"{url}/releases"), {"version": "1.2.3"})
            with self.assertRaisesRegex(ProbeError, "^source returned HTTP 503$"):
                self.probe.http(f"{url}/unavailable", "text/plain")
        self.assertEqual(requests, [("/releases", "application/json"), ("/unavailable", "text/plain")])

    def test_http_probe_reads_a_head_redirect_without_following_it(self):
        requests = []

        class Handler(BaseHTTPRequestHandler):
            def do_HEAD(self):
                requests.append((self.command, self.path))
                if self.path == "/latest":
                    self.send_response(302)
                    self.send_header("Location", "/release")
                elif self.path == "/ambiguous":
                    self.send_response(302)
                    self.send_header("Location", "/release")
                    self.send_header("Location", "/another-release")
                elif self.path == "/unavailable":
                    self.send_response(403)
                else:
                    self.send_response(200)
                self.end_headers()

            do_GET = do_HEAD

            def log_message(self, *_args):
                pass

        with serve_http(Handler) as url:
            self.assertEqual(self.probe.http_redirect(f"{url}/latest"), "/release")
            with self.assertRaisesRegex(ProbeError, "^source did not return a release redirect$"):
                self.probe.http_redirect(f"{url}/release")
            with self.assertRaisesRegex(ProbeError, "^source did not return a release redirect$"):
                self.probe.http_redirect(f"{url}/ambiguous")
            with self.assertRaisesRegex(ProbeError, "^source returned HTTP 403$"):
                self.probe.http_redirect(f"{url}/unavailable")
        self.assertEqual(requests, [("HEAD", "/latest"), ("HEAD", "/release"),
                                    ("HEAD", "/ambiguous"), ("HEAD", "/unavailable")])

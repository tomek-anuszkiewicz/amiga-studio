"""Check cancellation, failure propagation and worker isolation."""

from contextlib import redirect_stderr
from io import StringIO
import os
from pathlib import Path
from queue import Queue
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT / "tools/bootstrap"))
sys.path.insert(0, str(ROOT / "tools/bootstrap/html-to-markdown"))
from conversion import CodexClient
from conversion.cache import ResponseCache
from conversion.transport import CodexRetryableError
from conversion.parallel import convert_parallel
from conversion_client_fixtures import FakeTransport, config


class ParallelConversionTests(unittest.TestCase):
    def test_coordinator_interrupt_stops_worker_capacity_retries(self):
        waiting, woken = threading.Event(), threading.Event()
        cancelled = threading.Event()
        condition_wait = cancelled._cond.wait
        calls, accepted = [], []

        class CapacityTransport(FakeTransport):
            def run(self, selected, prompt, **options):
                calls.append(prompt)
                if len(calls) == 1:
                    raise CodexRetryableError("rateLimitExceeded")
                return {"text": '{"signal":"CCK"}', "status": "completed"}

        def observe_wait(timeout):
            # Event.wait holds the condition lock here. Event.set can acquire it
            # once Condition.wait has registered the worker and released the lock.
            waiting.set()
            notified = condition_wait(timeout)
            if notified:
                woken.set()
            return notified

        class InterruptingQueue(Queue):
            interrupted = False
            woke_after_interrupt = None

            def get(self):
                if not self.interrupted:
                    self.interrupted = True
                    if not waiting.wait(2):
                        raise AssertionError("Worker did not enter the retry wait")
                    raise KeyboardInterrupt
                if self.woke_after_interrupt is None:
                    self.woke_after_interrupt = woken.wait(2)
                    if not self.woke_after_interrupt:
                        # Release the worker for cleanup if cancellation failed.
                        cancelled.set()
                return super().get()

        with tempfile.TemporaryDirectory() as directory:
            def factory(*args, **kwargs):
                return CodexClient(*args, **kwargs, transport=CapacityTransport(),
                                   cache=ResponseCache(Path(directory) / "cache"))

            configured = config()
            configured["llm"]["concurrency"] = 2
            results = InterruptingQueue(maxsize=2)
            with patch("conversion.parallel.Queue", return_value=results), \
                    patch("conversion.parallel.Event", return_value=cancelled), \
                    patch.object(cancelled._cond, "wait", new=observe_wait), \
                    patch.dict(os.environ, {"LLM_STAGE_METRICS_FILE": str(Path(directory) / "metrics.json")}), \
                    redirect_stderr(StringIO()):
                with self.assertRaises(KeyboardInterrupt):
                    convert_parallel(configured, stage="html_to_markdown", operation="interrupted-retry",
                                     jobs=[0], convert=lambda client, job: client.generate_json("retry"),
                                     accept=lambda *result: accepted.append(result), client_factory=factory)
        self.assertTrue(results.woke_after_interrupt, "Coordinator cancellation did not wake the retry wait")
        self.assertEqual(calls, ["retry"])
        self.assertEqual(accepted, [])

    def test_single_worker_interrupt_runs_on_invoking_thread(self):
        caller = threading.get_ident()
        converted = []

        class Client:
            def __enter__(self):
                return self

            def __exit__(self, *_):
                pass

        def convert(client, job):
            converted.append(job)
            self.assertEqual(threading.get_ident(), caller)
            raise KeyboardInterrupt

        with self.assertRaises(KeyboardInterrupt):
            convert_parallel({"llm": {"concurrency": 1}}, stage="stage", operation="operation",
                             jobs=range(3), convert=convert, accept=lambda *_: self.fail("No result"),
                             client_factory=lambda *_, **__: Client())
        self.assertEqual(converted, [0])

    def test_worker_clients_are_isolated_and_accept_runs_on_coordinator(self):
        barrier = threading.Barrier(2)
        coordinator = threading.get_ident()
        clients, accepted = [], []

        class Client:
            def __enter__(self):
                self.owner = threading.get_ident()
                clients.append(self)
                return self

            def __exit__(self, *_):
                self.closed = True

        def convert(client, job):
            self.assertEqual(threading.get_ident(), client.owner)
            barrier.wait(timeout=3)
            return job * 2

        def accept(job, value):
            self.assertEqual(threading.get_ident(), coordinator)
            accepted.append((job, value))

        convert_parallel({"llm": {"concurrency": 2}}, stage="stage", operation="operation",
                         jobs=range(4), convert=convert, accept=accept,
                         client_factory=lambda *_, **__: Client())
        self.assertEqual(sorted(accepted), [(0, 0), (1, 2), (2, 4), (3, 6)])
        self.assertEqual(len(clients), 2)
        self.assertTrue(all(client.closed for client in clients))

    def test_failure_stops_pending_jobs_without_retry(self):
        calls = []

        class Client:
            def __enter__(self):
                return self

            def __exit__(self, *_):
                pass

        def convert(client, job):
            calls.append(job)
            raise RuntimeError("rate limit")

        with self.assertRaisesRegex(RuntimeError, "rate limit"):
            convert_parallel({"llm": {"concurrency": 1}}, stage="stage", operation="operation",
                             jobs=range(5), convert=convert, accept=lambda *_: self.fail("No result"),
                             client_factory=lambda *_, **__: Client())
        self.assertEqual(calls, [0])


if __name__ == "__main__":
    unittest.main()

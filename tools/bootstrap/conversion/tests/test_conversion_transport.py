"""Check Codex transport lifecycle, capabilities and error handling."""

from contextlib import redirect_stderr
from io import StringIO
import os
from pathlib import Path
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from types import SimpleNamespace
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT / "tools/bootstrap"))
sys.path.insert(0, str(ROOT / "tools/bootstrap/html-to-markdown"))
from support.transport import HtmlTransport
from conversion.config import selection
from conversion.transport import CodexRetryableError, CodexTransport
from conversion_client_fixtures import config


class WireClient:
    def __init__(self, *, status="completed", item_type="agentMessage", blocked=False):
        self.threads = []
        self.turns = []
        self.status, self.item_type, self.blocked = status, item_type, blocked
        self.closed = threading.Event()

    def thread_start(self, params):
        self.threads.append(params)
        return SimpleNamespace(thread=SimpleNamespace(id=str(len(self.threads))), model=params["model"],
                               reasoning_effort=SimpleNamespace(value=params["config"]["model_reasoning_effort"]),
                               instruction_sources=[], model_provider="openai", sandbox=SimpleNamespace(root=SimpleNamespace(type="readOnly")))

    def turn_start(self, thread_id, items, params):
        self.turns.append((thread_id, items, params))
        self.step = 0
        return SimpleNamespace(turn=SimpleNamespace(id="turn"))

    def next_turn_notification(self, turn_id):
        if self.blocked:
            self.closed.wait(2)
            raise RuntimeError("Transport closed")
        self.step += 1
        if self.step == 1:
            method = "item/completed"
            payload = {"item": {"type": self.item_type, "phase": "final_answer", "text": "complete"}}
        else:
            method = "turn/completed"
            payload = {"turn": {"status": self.status, "error": None}}
        return SimpleNamespace(method=method, payload=SimpleNamespace(model_dump=lambda **_: payload))

    def close(self):
        self.closed.set()


class TransportTests(unittest.TestCase):
    def test_runtime_capability_validation(self):
        transport = HtmlTransport.__new__(HtmlTransport)
        transport.models = [{"model": "gpt-6.1-sol", "supportedReasoningEfforts": [{"reasoningEffort": "medium"}], "inputModalities": ["text"]}]
        selected = selection(config(), "html_to_markdown")
        transport.validate(selected)
        with self.assertRaises(ValueError):
            transport.validate(selected, images=True)
        for field in ("model", "reasoning_effort"):
            value_config = config()
            value_config["llm"]["stages"]["html_to_markdown"][field] = "unsupported"
            with self.assertRaises(ValueError):
                transport.validate(selection(value_config, "html_to_markdown"))

    def transport(self, wire):
        transport = HtmlTransport.__new__(HtmlTransport)
        transport._client = wire
        transport._directory = SimpleNamespace(name="isolated-cwd")
        transport.models = [{"model":"gpt-6.1-sol", "supportedReasoningEfforts":[{"reasoningEffort":"medium"}], "inputModalities":["text","image"]}]
        return transport

    def test_fresh_thread_original_image_and_explicit_effort(self):
        wire = WireClient()
        original_notification = wire.next_turn_notification
        notifications = [SimpleNamespace(method="item/agentMessage/delta",
                                         payload=SimpleNamespace(model_dump=lambda **_: {"delta": "private response"}))]
        wire.next_turn_notification = lambda turn_id: (
            notifications.pop() if notifications else original_notification(turn_id))
        transport = self.transport(wire)
        selected = selection(config(), "html_to_markdown")
        output = StringIO()
        with patch.dict(os.environ, {"CONVERSION_TRACE": "1"}), redirect_stderr(output):
            transport.run(selected, "private prompt", images=[Path("image.png")])
        trace = output.getvalue()
        self.assertIn("request.sent", trace)
        self.assertNotIn("turn.event", trace)
        self.assertNotIn("delta", trace)
        self.assertNotIn("thread.started", trace)
        self.assertNotIn("turn.finished", trace)
        self.assertNotIn("private prompt", trace)
        self.assertNotIn("image.png", trace)
        transport.run(selected, "two")
        self.assertEqual(len(wire.threads), 2)
        self.assertTrue(all(p["sandbox"] == "read-only" and p["ephemeral"] for p in wire.threads))
        self.assertTrue(all(p['baseInstructions'] == '' and p['developerInstructions'] == '' for p in wire.threads))
        self.assertEqual(wire.turns[0][1], [{'type': 'text', 'text': 'private prompt'},
            {'type': 'localImage', 'path': str(Path('image.png').resolve()), 'detail': 'original'}])
        self.assertEqual(wire.turns[1][1], [{'type': 'text', 'text': 'two'}])
        self.assertTrue(all(set(turn[2]) == {'model', 'effort'} for turn in wire.turns))
        self.assertEqual(wire.turns[0][1][1]["detail"], "original")
        self.assertEqual(wire.turns[0][2]["effort"], "medium")
        pdf_config = {"llm": {"stages": {"03_page_conversion": {"model": "gpt-6.1-sol", "reasoning_effort": "medium"}}}}
        transport.models = []
        CodexTransport.run(transport, selection(pdf_config, "03_page_conversion"), "PDF without catalog precheck")
        self.assertEqual(len(wire.threads), 3)
        self.assertEqual(wire.threads[-1]['baseInstructions'], '')
        self.assertEqual(wire.threads[-1]['developerInstructions'], '')
        self.assertEqual(wire.turns[-1][1], [{'type': 'text', 'text': 'PDF without catalog precheck'}])
        self.assertEqual(set(wire.turns[-1][2]), {'model', 'effort'})

    def test_timeout_closes_transport_and_rejects_completion(self):
        wire = WireClient(blocked=True)
        with self.assertRaises(TimeoutError):
            self.transport(wire).run(selection(config(), "html_to_markdown"), "timeout", timeout=0.02)
        self.assertTrue(wire.closed.is_set())

    def test_cancel_closes_active_transport_before_timeout(self):
        wire = WireClient(blocked=True)
        cancelled = threading.Event()
        transport = self.transport(wire)
        with ThreadPoolExecutor(max_workers=1) as pool:
            result = pool.submit(CodexTransport.run, transport, selection(config(), "html_to_markdown"),
                                 "cancel", timeout=10, cancelled=cancelled)
            deadline = time.monotonic() + 2
            while not wire.turns and time.monotonic() < deadline:
                time.sleep(0.01)
            self.assertTrue(wire.turns)
            cancelled.set()
            with self.assertRaisesRegex(RuntimeError, 'stopped'):
                result.result(timeout=1)
        self.assertTrue(wire.closed.is_set())

    def test_interrupted_and_tool_results_are_rejected(self):
        for wire in (WireClient(status="interrupted"), WireClient(item_type="commandExecution")):
            with self.assertRaises(RuntimeError):
                self.transport(wire).run(selection(config(), "html_to_markdown"), "reject")

    def test_unexpected_image_view_reports_path_and_request_context(self):
        wire = WireClient()
        payload = {"item": {"type": "imageView", "id": "image-item", "path": "requested.png"}}
        wire.next_turn_notification = lambda _: SimpleNamespace(
            method="item/completed", payload=SimpleNamespace(model_dump=lambda **_: payload))
        with self.assertRaises(RuntimeError) as caught:
            self.transport(wire).run(selection(config(), "html_to_markdown"), "inspect", images=[Path("input.png")])
        for detail in ("requested.png", "image-item", "input.png", "thread_id", "turn_id"):
            self.assertIn(detail, str(caught.exception))

    def test_image_view_of_attached_image_keeps_waiting_for_final_answer(self):
        wire = WireClient()
        original = wire.next_turn_notification
        payload = {"item": {"type": "imageView", "id": "image-item",
                            "path": str(Path("input.png").resolve())}}
        events = [SimpleNamespace(method="item/completed",
                                  payload=SimpleNamespace(model_dump=lambda **_: payload))]
        wire.next_turn_notification = lambda turn_id: events.pop() if events else original(turn_id)
        result = self.transport(wire).run(selection(config(), "html_to_markdown"),
                                          "inspect", images=[Path("input.png")])
        self.assertEqual(result["text"], "complete")
        self.assertEqual(result["status"], "completed")

    def test_image_view_without_attached_image_or_path_is_rejected(self):
        for path, images in ((str(Path("input.png").resolve()), []), (None, [Path("input.png")])):
            wire = WireClient()
            payload = {"item": {"type": "imageView", "path": path}}
            wire.next_turn_notification = lambda _: SimpleNamespace(
                method="item/completed", payload=SimpleNamespace(model_dump=lambda **_: payload))
            with self.subTest(path=path), self.assertRaises(RuntimeError):
                self.transport(wire).run(selection(config(), "html_to_markdown"), "inspect", images=images)

    def test_capacity_notification_aborts_runtime_retry(self):
        for info, expected in (
                ("rateLimitExceeded", CodexRetryableError),
                ({"httpConnectionFailed": {"httpStatusCode": 429}}, CodexRetryableError),
                ("usageLimitExceeded", RuntimeError), ("sessionBudgetExceeded", RuntimeError),
                ("serverOverloaded", CodexRetryableError),
                ({"httpConnectionFailed": {"httpStatusCode": 503}}, CodexRetryableError)):
            wire = WireClient()
            payload = {"error": {"message": "Capacity exhausted", "codexErrorInfo": info},
                       "willRetry": True}
            wire.next_turn_notification = lambda _: SimpleNamespace(
                method="error", payload=SimpleNamespace(model_dump=lambda **_: payload))
            with self.subTest(info=info):
                with self.assertRaises(expected) as caught:
                    self.transport(wire).run(selection(config(), "html_to_markdown"), "stop")
                self.assertIs(type(caught.exception), expected)
                self.assertTrue(wire.closed.is_set())

    def test_terminal_capacity_error_is_retryable(self):
        for info in ("rateLimitExceeded", "serverOverloaded",
                     {"httpConnectionFailed": {"httpStatusCode": 429}},
                     {"httpConnectionFailed": {"httpStatusCode": 503}}):
            wire = WireClient()
            payload = {"turn": {"status": "failed", "error": {
                "message": "Temporary capacity failure", "codexErrorInfo": info}}}
            wire.next_turn_notification = lambda _: SimpleNamespace(
                method="turn/completed", payload=SimpleNamespace(model_dump=lambda **_: payload))
            with self.subTest(info=info), self.assertRaises(CodexRetryableError):
                self.transport(wire).run(selection(config(), "html_to_markdown"), "retry")


if __name__ == "__main__":
    unittest.main()

"""Check model requests, validation and cache behavior through the conversion client."""

from contextlib import redirect_stderr
from io import StringIO
import json
import os
from pathlib import Path
import sys
import threading
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT / "tools/bootstrap"))
sys.path.insert(0, str(ROOT / "tools/bootstrap/html-to-markdown"))
from conversion import CodexClient
from support.client import HtmlClient
from conversion.cache import ResponseCache, digest, identity
from conversion.config import selection
from conversion.transport import CodexRetryableError, _raise_capacity_error
from conversion_client_fixtures import ConversionClientFixture, FakeTransport, config


class ClientTests(ConversionClientFixture):
    def test_json_requests_share_bound_selection(self):
        transport = FakeTransport()
        client = CodexClient(config(), stage="html_to_markdown", transport=transport, cache=self.cache, operation="html_to_markdown")
        image = Path(self.tmp.name) / "image.png"
        image.write_bytes(b"sample")
        transport.text = '{"signal":"CCK"}'
        self.assertEqual(client.generate_json("json"), {"signal": "CCK"})
        self.assertEqual({call[0] for call in transport.calls}, {client.selected})
        self.assertNotIn("schema", transport.calls[-1][2])
        self.assertEqual(client.generate_json("prompt-only JSON", image_path=image), {"signal": "CCK"})
        self.assertNotIn("schema", transport.calls[-1][2])

    def test_cancelled_response_is_not_cached(self):
        cancelled = threading.Event()

        class CompletingAfterCancel(FakeTransport):
            def run(self, selected, prompt, **options):
                self.assert_cancelled = options['cancelled'] is cancelled
                cancelled.set()
                return {"text": '{"signal":"late"}', "status": "completed"}

        transport = CompletingAfterCancel()
        with CodexClient(config(), stage="html_to_markdown", operation="cancelled",
                         transport=transport, cache=self.cache, cancelled=cancelled) as client:
            with self.assertRaisesRegex(RuntimeError, 'stopped'):
                client.generate_json("cancelled request")
        self.assertTrue(transport.assert_cancelled)
        self.assertFalse(self.cache.directory.exists())

    def test_json_application_validator_runs_before_caching_and_on_reuse(self):
        def check(value):
            if value != {'signal': 'CCK'}:
                raise ValueError('Changed source content')
        transport = FakeTransport(text='{"signal":"wrong"}')
        with CodexClient(config(), stage='html_to_markdown', transport=transport,
                         cache=self.cache, operation='validated-json') as client:
            with self.assertRaisesRegex(ValueError, 'Changed source content'):
                client.generate_json('same request', validator=check)
            transport.text = '{"signal":"CCK"}'
            self.assertEqual(client.generate_json('same request', validator=check), {'signal': 'CCK'})
            self.assertEqual(len(transport.calls), 2)
        unused = FakeTransport(error=AssertionError('Should use validated cache'))
        with CodexClient(config(), stage='html_to_markdown', transport=unused,
                         cache=self.cache, operation='validated-json') as client:
            self.assertEqual(client.generate_json('same request', validator=check), {'signal': 'CCK'})
            def reject(value):
                raise ValueError('New guard rejects this response')
            with self.assertRaisesRegex(RuntimeError, 'Invalid cached conversion response'):
                client.generate_json('same request', validator=reject)
            self.assertEqual(unused.calls, [])

    def test_cache_hits_do_not_make_requests(self):
        image = Path(self.tmp.name) / "image.png"
        image.write_bytes(b"sample image")
        for method, arguments, response in (
            ("generate_text", {}, "Saved text"),
            ("generate_json", {"image_path": image}, '{"signal":"CCK"}'),
        ):
            with self.subTest(method=method):
                cache_directory = Path(self.tmp.name) / method
                transport = FakeTransport(text=response)
                with HtmlClient(config(), stage="html_to_markdown", transport=transport,
                                 cache=ResponseCache(cache_directory)) as first:
                    expected = getattr(first, method)("sample", **arguments)
                    self.assertEqual((first.call_count, first.cached_call_count), (1, 0))
                unused = FakeTransport(error=RuntimeError("Cache replay must not call the model"))
                with HtmlClient(config(), stage="html_to_markdown", transport=unused,
                                 cache=ResponseCache(cache_directory)) as replay:
                    self.assertEqual(getattr(replay, method)("sample", **arguments), expected)
                    self.assertEqual((replay.call_count, replay.cached_call_count), (0, 1))
                    self.assertTrue(replay.metrics[-1]["cached"])
                self.assertEqual(len(transport.calls), 1)
                self.assertEqual(unused.calls, [])

    def test_request_delay_starts_after_response_and_skips_cache(self):
        paced = config()
        paced["llm"]["post_request_delay_seconds"] = 60
        clock = [0.0]
        starts = []

        class SlowTransport(FakeTransport):
            def run(self, selected, prompt, **options):
                starts.append(clock[0])
                clock[0] += 90
                return super().run(selected, prompt, **options)

        transport = SlowTransport(text="Saved text")
        output = StringIO()
        with patch("conversion.client.time.monotonic", side_effect=lambda: clock[0]), \
                patch("conversion.client.time.sleep", side_effect=lambda seconds: clock.__setitem__(0, clock[0] + seconds)) as sleep, \
                patch.dict(os.environ, {"CONVERSION_TRACE": "1"}), redirect_stderr(output):
            with CodexClient(paced, stage="html_to_markdown", operation="paced",
                             transport=transport, cache=self.cache) as client:
                client._generate("first")
                client._generate("first")
                client._generate("second")
        self.assertEqual(len(transport.calls), 2)
        sleep.assert_called_once()
        self.assertEqual(sleep.call_args.args[0], 60)
        self.assertEqual(starts, [0, 150])
        self.assertEqual(output.getvalue().count("request.completed"), 2)
        self.assertNotIn("cache", output.getvalue())
        self.assertIn("request.wait", output.getvalue())
        self.assertNotIn("Saved text", output.getvalue())

    def test_operation_cache_survives_stage_rename(self):
        original = config()
        renamed = {"llm": {"stages": {"renamed_stage": original["llm"]["stages"]["html_to_markdown"]}}}
        with CodexClient(original, stage="html_to_markdown", operation="html_to_markdown",
                         transport=FakeTransport(text="Cached response"), cache=self.cache) as first:
            first._generate("same request")
        unused = FakeTransport(error=AssertionError("Stage rename must reuse the cache"))
        with CodexClient(renamed, stage="renamed_stage", operation="html_to_markdown",
                         transport=unused, cache=self.cache) as replay:
            self.assertEqual(replay._generate("same request"), "Cached response")
            self.assertEqual((replay.call_count, replay.cached_call_count), (0, 1))
            self.assertEqual(replay.metrics[-1]["stage"], "renamed_stage")
        self.assertEqual(unused.calls, [])
        written = json.loads(self.metrics.read_text(encoding="utf-8"))
        self.assertEqual([(request["stage"], request["cached"]) for request in written["requests"]],
                         [("html_to_markdown", False), ("renamed_stage", True)])

    def test_capacity_backoff_doubles_and_resets_after_success(self):
        instances, calls = [], []
        outcomes = ["rateLimitExceeded", "serverOverloaded",
                    {"httpConnectionFailed": {"httpStatusCode": 503}},
                    None, "serverOverloaded", None]
        image = Path(self.tmp.name) / "image.png"
        image.write_bytes(b"sample")

        class RetryingTransport(FakeTransport):
            def __init__(self):
                super().__init__(text='{"signal":"CCK"}')
                self.closed = False
                instances.append(self)

            def run(self, selected, prompt, **options):
                calls.append((selected, prompt, options))
                info = outcomes.pop(0)
                if info is not None:
                    _raise_capacity_error({"codexErrorInfo": info})
                return super().run(selected, prompt, **options)

            def close(self):
                self.closed = True

        def waiting(seconds):
            self.assertTrue(instances[-1].closed)
            selected, prompt, options = calls[-1]
            request = identity(selected, prompt, options["images"], operation="retry")
            self.assertIsNone(self.cache.load(request))

        output = StringIO()
        with patch("conversion.client.time.sleep", side_effect=waiting) as sleep, redirect_stderr(output):
            with CodexClient(config(), stage="html_to_markdown", operation="retry",
                             transport=RetryingTransport(), cache=self.cache) as client:
                for prompt in ("first", "first", "second"):
                    self.assertEqual(client.generate_json(prompt, image_path=image), {"signal": "CCK"})
        self.assertEqual([call.args[0] for call in sleep.call_args_list], [60, 120, 240, 60])
        self.assertEqual(calls[:4], [calls[0]] * 4)
        self.assertEqual(calls[4:], [calls[4]] * 2)
        self.assertEqual(calls[0][2], {"images": [image], "timeout": 180})
        self.assertEqual((client.call_count, client.cached_call_count), (6, 1))
        self.assertEqual(len(client.metrics), 7)
        self.assertEqual(sum(metric.get("status") == "failed" for metric in client.metrics), 4)
        self.assertEqual(len(instances), 5)
        self.assertTrue(all(transport.closed for transport in instances))
        self.assertEqual(output.getvalue().count("retrying the same request"), 4)
        self.assertIn("Codex rate limit (429)", output.getvalue())
        self.assertIn("Codex server overloaded (503)", output.getvalue())

    def test_capacity_wait_can_be_cancelled_or_interrupted(self):
        for use_cancel_event in (True, False):
            with self.subTest(use_cancel_event=use_cancel_event):
                cancelled = threading.Event() if use_cancel_event else None
                transport = FakeTransport(error=CodexRetryableError("serverOverloaded"))
                output = StringIO()
                waiter = (patch.object(cancelled, "wait", return_value=True) if cancelled is not None
                          else patch("conversion.client.time.sleep", side_effect=KeyboardInterrupt))
                with waiter as wait, redirect_stderr(output):
                    with CodexClient(config(), stage="html_to_markdown", operation="interrupted-retry",
                                     transport=transport, cache=self.cache, cancelled=cancelled) as client:
                        expected = RuntimeError if use_cancel_event else KeyboardInterrupt
                        with self.assertRaises(expected):
                            client.generate_json("interrupted")
                wait.assert_called_once_with(60)
                self.assertEqual(len(transport.calls), 1)
                self.assertFalse(self.cache.directory.exists())

    def test_request_changes_make_new_calls_and_cache_the_new_response(self):
        images = [Path(self.tmp.name) / name for name in ("a.png", "b.png")]
        for changed_field in ("prompt", "model", "reasoning_effort", "operation", "image_contents", "image_order"):
            with self.subTest(changed_field=changed_field):
                for index, image in enumerate(images):
                    image.write_bytes(str(index).encode())
                cache = ResponseCache(Path(self.tmp.name) / changed_field)
                with CodexClient(config(), stage="html_to_markdown", transport=FakeTransport(text='{"signal":"old"}'), cache=cache, operation="html_to_markdown") as first:
                    self.assertEqual(first.generate_json("sample", image_path=images), {"signal": "old"})
                changed = config()
                stage, operation, prompt, ordered_images = "html_to_markdown", "html_to_markdown", "sample", images
                if changed_field == "prompt":
                    prompt = "changed prompt"
                elif changed_field in ("model", "reasoning_effort"):
                    changed["llm"]["stages"][stage][changed_field] = "other-model" if changed_field == "model" else "high"
                elif changed_field == "operation":
                    operation = "different_operation"
                elif changed_field == "image_contents":
                    images[0].write_bytes(b"changed image at the same path")
                elif changed_field == "image_order":
                    ordered_images = images[::-1]
                transport = FakeTransport(text='{"signal":"new"}')
                with CodexClient(changed, stage=stage, transport=transport, cache=cache, operation=operation) as client:
                    self.assertEqual(client.generate_json(prompt, image_path=ordered_images), {"signal": "new"})
                    self.assertEqual((client.call_count, client.cached_call_count), (1, 0))
                self.assertEqual(len(transport.calls), 1)
                unused = FakeTransport(error=RuntimeError("Changed request replay must use cache"))
                with CodexClient(changed, stage=stage, transport=unused, cache=cache, operation=operation) as replay:
                    self.assertEqual(replay.generate_json(prompt, image_path=ordered_images), {"signal": "new"})
                    self.assertEqual((replay.call_count, replay.cached_call_count), (0, 1))
                self.assertEqual(unused.calls, [])

    def test_unreadable_incomplete_and_mismatched_cache_entries_are_refetched(self):
        request = identity(selection(config(), "html_to_markdown"), "sample", [], operation="html_to_markdown")
        valid = {"identity": request, "status": "completed", "text": "Old response"}
        mismatch = {**request, "engine": "legacy-engine"}
        bodies = {
            "invalid_json": "truncated {",
            "non_object": "[]",
            "incomplete": json.dumps({**valid, "status": "interrupted"}),
            "mismatched_identity": json.dumps({**valid, "identity": mismatch}),
        }
        self.cache.directory.mkdir()
        path = self.cache.directory / f"{digest(request)}.json"
        for case, body in bodies.items():
            with self.subTest(case=case):
                path.write_text(body, encoding="utf-8")
                transport = FakeTransport(text="Fresh response")
                with self.client(transport) as client:
                    self.assertEqual(client.generate_text("sample"), "Fresh response")
                    self.assertEqual((client.call_count, client.cached_call_count), (1, 0))
                self.assertEqual(len(transport.calls), 1)
                self.assertEqual(self.cache.load(request)["text"], "Fresh response")

    def test_cached_json_is_parsed_before_reuse_without_model_calls(self):
        request = identity(selection(config(), "html_to_markdown"), "sample", [], operation="html_to_markdown")
        for response in ("truncated {", ""):
            with self.subTest(response=response):
                self.cache.save(request, {"status": "completed", "text": response})
                transport = FakeTransport()
                with self.client(transport) as client:
                    with self.assertRaisesRegex(RuntimeError, "Invalid cached conversion response"):
                        client.generate_json("sample")
                    self.assertEqual((client.call_count, client.cached_call_count), (0, 0))
                self.assertEqual(transport.calls, [])
                self.assertEqual(self.cache.load(request)["text"], response)

    def test_environment_cache_directory_and_explicit_cache_are_isolated(self):
        environment_directory = Path(self.tmp.name) / "environment-cache"
        explicit_directory = Path(self.tmp.name) / "explicit-cache"
        with patch.dict(os.environ, {"CONVERSION_CACHE_DIR": str(environment_directory)}):
            with HtmlClient(config(), transport=FakeTransport(text="Environment response")) as client:
                self.assertEqual(client.generate_text("sample"), "Environment response")
                self.assertEqual(client.cache.directory, environment_directory)
            with HtmlClient(config(), transport=FakeTransport(text="Explicit response"),
                             cache=ResponseCache(explicit_directory)) as client:
                self.assertEqual(client.generate_text("sample"), "Explicit response")
                self.assertEqual(client.cache.directory, explicit_directory)
            unused = FakeTransport(error=RuntimeError("Environment cache replay must not call the model"))
            with HtmlClient(config(), transport=unused) as replay:
                self.assertEqual(replay.generate_text("sample"), "Environment response")
                self.assertEqual((replay.call_count, replay.cached_call_count), (0, 1))
            self.assertEqual(unused.calls, [])

    def test_cache_identity_changes_with_effort_images_and_order(self):
        images = [Path(self.tmp.name) / name for name in ("a.png", "b.png")]
        for index, path in enumerate(images):
            path.write_bytes(str(index).encode())
        selected = selection(config(), "html_to_markdown")
        first = identity(selected, "sample", images, operation="html_to_markdown")
        variants = [identity(selected, "other", images, operation="html_to_markdown"),
                    identity(selected, "sample", images[::-1], operation="html_to_markdown")]
        changed = config()
        changed["llm"]["stages"]["html_to_markdown"]["reasoning_effort"] = "high"
        variants.append(identity(selection(changed, "html_to_markdown"), "sample", images, operation="html_to_markdown"))
        for field in ("BASE_INSTRUCTIONS", "DEVELOPER_INSTRUCTIONS", "SDK_VERSION", "CONTRACT_VERSION"):
            with patch(f"conversion.cache.{field}", "changed cache contract"):
                variants.append(identity(selected, "sample", images, operation="html_to_markdown"))
        images[0].write_bytes(b"changed")
        variants.append(identity(selected, "sample", images, operation="html_to_markdown"))
        self.assertEqual(len({digest(first), *(digest(v) for v in variants)}), len(variants) + 1)
        self.assertEqual(first["engine"], "codex-chatgpt")

    def test_failed_interrupted_empty_and_invalid_json_never_cached(self):
        for transport in (FakeTransport(status="failed"), FakeTransport(status="interrupted"), FakeTransport(text=""),
                          FakeTransport(text="truncated {")):
            with self.subTest(text=transport.text, status=transport.status), self.assertRaises(Exception):
                self.client(transport).generate_json("JSON response")
        self.assertFalse(self.cache.directory.exists())

    def test_auth_quota_timeout_propagate_without_retries(self):
        for error in (RuntimeError("Authentication required"), RuntimeError("Quota exceeded"), TimeoutError("Deadline exceeded")):
            transport = FakeTransport(error=error)
            with self.subTest(error=error), self.assertRaises(type(error)):
                self.client(transport).generate_text("failure")
            self.assertEqual(len(transport.calls), 1)
        self.assertFalse(self.cache.directory.exists())

    def test_invalid_json_reports_complete_response_and_request_context(self):
        response = '{"format" "markdown", "md_text": "broken"}\n'
        image = Path(self.tmp.name) / "table.png"
        image.write_bytes(b"image fixture")
        with self.assertRaises(json.JSONDecodeError) as caught:
            self.client(FakeTransport(text=response)).generate_json("table", image_path=image)
        diagnostic = json.loads(caught.exception.__notes__[0])
        self.assertEqual(diagnostic["response"], response)
        self.assertEqual(diagnostic["input_images"], [str(image.resolve())])
        self.assertIn("stage", diagnostic)
        self.assertIn("operation", diagnostic)
        self.assertFalse(self.cache.directory.exists())

    def test_pdf_json_uses_prompt_without_local_schema_enforcement(self):
        pdf_config = {"llm": {"extra": True, "stages": {"03_page_conversion": {"model": "fixture", "reasoning_effort": "medium", "extra": "retained"}}}}
        transport = FakeTransport(text='{"segments": "unvalidated"}')
        transport.validate = lambda *args, **kwargs: self.fail("PDF model configuration must not be locally validated")
        with CodexClient(pdf_config, stage="03_page_conversion", transport=transport, cache=self.cache, operation="pdf_page_to_objects") as client:
            result = client.generate_json("PDF")
            self.assertEqual(result, {"segments": "unvalidated"})
            client.generate_json("PDF")
            self.assertEqual(len(transport.calls), 1)


if __name__ == "__main__":
    unittest.main()

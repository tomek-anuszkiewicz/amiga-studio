# Shared Conversion Client

The PDF and HTML converters and the Book Review commands that explicitly call
Codex use the same client. It signs in, sends requests, saves completed responses
for reuse and records metrics. The client is `CodexClient`. Use each program's
README to configure or run it. To find the rules for what the
model should produce, use its prompt.

## Execution

The client uses your ChatGPT sign-in to send requests through the project's
pinned Codex SDK and app server. The [transport code](transport.py) requires
ChatGPT authentication and starts each request in a fresh read-only thread
with the selected model and reasoning effort.
Base/developer instructions are empty, repository instructions are disabled, and
shell, web, MCP, app and agent tools are disabled.

Each request carries the prompt and source data. The transport sends any attached
images at `detail: original`. It sends no separate output schema. Before returning
a result, the transport checks the settings the thread used and confirms that the
turn succeeded. Failures stop conversion without switching model, effort or
provider. The transport accepts an `imageView` event only if its resolved path
matches the resolved path of an image attached to the same request. It logs the
repeated view and continues waiting for the final response. It rejects all other
image paths and tool items.
For HTTP 429/503, `rateLimitExceeded` and `serverOverloaded` errors, the
converter closes the affected transport before retrying the same request
through a fresh transport. It waits 60 seconds before the first retry. With
consecutive retryable failures the wait doubles, following the sequence 60,
120, 240 seconds and so on, with no retry limit. A successful
response resets the next retry wait to 60 seconds.
Each attempt has its own request timeout. Time spent waiting to retry falls
outside that timeout. The converter prints those waits even when tracing is
off. You can interrupt them with Ctrl+C.
Other failures, including usage and session-budget limits, still stop conversion.
When the Codex app server sends a capacity error notification, the converter
closes that server connection immediately, even if Codex indicates an internal
retry. For the retryable errors above, the wrapper (`CodexClient`) waits and
starts a fresh transport. In parallel PDF stages, each worker has its own
transport and calculates its retry waits independently.
If you interrupt a parallel PDF stage or one worker fails, the coordinator
signals every client to close the connections used by active requests and stop
waiting to send or retry them. It then waits for the workers to finish.
`llm.post_request_delay_seconds` optionally delays a new request to the same
client until the specified time has elapsed since the previous model response.
The delay excludes response generation time. A cache hit neither waits nor
resets the delay. Set `llm.concurrency: 1` to apply the delay to the entire PDF
conversion stage.

Set `CONVERSION_TRACE=1` to print a concise live trace to stderr. It shows
waits imposed by request spacing, requests sent to Codex and whether each request
finished or failed. The trace gives the worker, thread and turn IDs for sent
requests.
It omits prompt, image and response content and fragments of streaming
notifications. Cached results produce no trace events. An allowed `imageView`
is an event within the same request. The converter handles it without sending
a follow-up turn.

The HTML converter checks configuration and capabilities and validates Markdown
responses. PDF Stages 03 and 05 parse JSON without enforcing a local response
schema. Stage 08 validates proofreading patch targets before applying the
patches. A successful request confirms execution. Transcription quality
requires a separate assessment.

## Cache and metrics

The [response cache](cache.py) uses `tools/bootstrap/.cache/codex` by default.
It identifies each request by its stable operation ID, model and effort, pinned
runtime, contract version, execution settings, prompt, ordered image-byte
hashes and image detail. Stage names and numbers label execution only.

The cache stores only completed responses. It excludes invalid JSON, invalid
HTML-converter Markdown and JSON rejected by an explicitly supplied application
validator. That validator also checks cached responses when the client reuses
them. Metrics distinguish new calls, cache hits and execution time. Token usage
returned from cache belongs to the original request.

JSON parsing failures include the full model response, stage, operation and input
image paths in exception notes printed to the console. Stage 05 also identifies
the failing table. These diagnostics do not repair or cache invalid responses.

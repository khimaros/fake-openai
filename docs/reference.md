# fake-openai reference

complete endpoint, response spec, behavior flag, admin API, and Python client reference for `fake-openai`.

## endpoints

- `POST /v1/chat/completions` -- returns the next programmed response, or a fixed
  fallback stream when the queue is empty. honors the request's `stream` flag
  (SSE when true or absent, a single `chat.completion` JSON when false).
- `GET /v1/models` -- lists the configured models (default `fake-model`) for
  provider introspection.
- `GET /v1/models/{id}` -- returns one model object, or 404 if unknown.
- `POST /v1/audio/speech` -- text-to-speech. returns deterministic PCM: raw
  `audio/pcm` bytes, or `text/event-stream` `speech.audio.delta` frames when the
  body sets `stream_format: "sse"`. both transports carry the SAME payload -- a
  positional ramp (`i % 251`), not silence -- so a consumer can assert the audio
  it received is the audio that was sent, in order and unshifted. the period is
  coprime with the 2-byte `s16_le` sample width, so a stream that slipped by one
  byte cannot coincidentally re-align. `--speech-file` / `--speech-for` serve
  fixture WAV/PCM audio when a test needs real speech over the wire.
- `POST /v1/audio/transcriptions` -- speech-to-text. accepts a multipart upload
  and returns a fixed `{"text": ...}` transcript (configurable with `--transcript`
  or `--empty-transcript`). the audio it carried is MEASURED into the capture as
  `audio: {bytes, samples, peak, rms, silent}`, so a caller can prove it sent
  speech rather than silence -- `body` is lossy for binary and cannot answer that.
- `GET /v1/audio/voices` -- lists a default voice for onboarding probes.
- `POST /v1/audio/voices` -- voice cloning. accepts a multipart sample and
  returns the created voice, named after the request's `name` field (default
  `cloned-voice`), which a caller feeds back as the `voice` of a later speech
  request.
- `GET /v1/voices` -- the registry list, as `{"voices": [{"name", "format"}]}`:
  the preset plus everything enrolled so far.
- `POST /v1/voices` -- registry enrolment, the shape crispasr-style servers
  carry. takes the sample as `voice` and the transcript as `transcript`, and
  requires a `consent_attestation` field -- without it the reply is `400` with
  `code: "consent_required"`. answers `201 {"name", "format", "size_bytes"}`,
  describing the stored file rather than an OpenAI voice object. re-enrolling a
  taken name returns `409` until the request adds `?force=true`;
  `POST /__admin/reset` empties the registry.
- `POST /v1/images/generations` -- returns a real 1x1 PNG, honoring `n` and
  `response_format` (`b64_json` default, or a `data:` URL).
- `GET /props`, `POST /tokenize`, `POST /completion` -- `llama.cpp` native
  endpoints behind `--llamacpp` (default off).
- `POST /embedding`, `POST /embeddings`, `POST /v1/embeddings` -- embedding
  server endpoints behind `--llamacpp --pooling none|last` (default off).
- `POST /v1beta/interactions` -- Gemini interactions API behind `--gemini`
  (default off). requests asking for audio (`response_format.type == "audio"`)
  get PCM (`step.delta` base64 `audio/l16` when streaming, or one WAV in
  `steps[].content[]` otherwise); other requests get the configured transcript
  as text. missing `x-goog-api-key` returns 401 in Google's error envelope.

any other path returns 404 with an `endpoints` listing of what is currently
served. disabled families are omitted from the listing.

## models and metadata

`--models a,b` lists bare IDs. `--models-json` (or `PUT /__admin/models`) takes
full model objects, reported verbatim, with standard OpenAI fields filled in
where absent:

```json
[{"id": "qwen3.6-27b:Q8_0",
  "meta": {"llamaswap": {"aliases": ["llm-1"], "modsi": "text,image", "modso": "text"}}}]
```

a TTS model may also carry `"voices"`, the comma-separated speaker presets baked
into it. `clients/python/fakeopenai.py` provides a `llamaswap_model()` builder
for this metadata.

## llama-swap extensions

`--llamaswap` (or behavior `llamaswap`, default off) enables:

- `/upstream/<model>/v1/...` (and `/upstream/<model>/<native-path>` with
  `--llamacpp`): strips the gateway prefix and routes to the same handler.
- `GET /v1/models/{id}` alias resolution via `meta.llamaswap.aliases`.

## llama.cpp native API

`--llamacpp` (or behavior `llamacpp`, default off) serves native endpoints off
the origin (`root_url` in the Python client):

- `GET /props` -- `chat_template` (`--chat-template` or behavior `chat_template`),
  BOS/EOS tokens, and `n_vocab`.
- `POST /tokenize` -- byte-level vocabulary: one ID per byte (0..255), BOS 256,
  EOS 257, 258 pieces total.
- `POST /completion` -- one scored position returning
  `completion_probabilities[0].top_logprobs` (`{id, prob, logprob, token}`),
  sorted by probability and padded or truncated to `min(n_probs, n_vocab)`
  (default `n_probs` 64). probabilities are returned unrenormalised.

scoring uses its own FIFO queue (`POST /__admin/probs`) and optional fallback
(`--default-probs` / `PUT /__admin/default_probs`):

```json
{"probs": {"A": 0.25, "B": 0.75}, "cache_n": 30, "delay_ms": 0}
{"probs": {"65": 0.9, "66": 0.1}}
{"status": 503, "error": "model not loaded"}
```

native errors return a bare `{"error": "..."}` string rather than an OpenAI
error object.

### hidden states and embeddings

`--pooling none|last` (with `--llamacpp`, default off) enables:

- `POST /embedding`, `POST /embeddings` -- native routes accepting `content`
  (text or token ID array). `none` returns one row per token; `last` returns one
  row.
- `POST /v1/embeddings` -- OpenAI route accepting `input`. `last` returns
  `data[0].embedding` with `usage.prompt_tokens`; `none` returns llama-server's
  400 (`Pooling type 'none' is not OAI compatible`).

non-final rows are derived from each token ID (the ID repeated across the width);
the final position is scripted through `POST /__admin/embeddings` and
`PUT /__admin/default_embedding` (default width 8 when unscripted):

```json
{"vector": [0.5, -1.25, 3.0]}
{"status": 503, "error": "model is loading"}
```

under `last`, the vector is normalised to unit length unless the request sends
`embd_normalize: -1`. under `none`, nothing is normalised.

## programming responses

three channels feed one chat FIFO queue (`--responses <path>`, `--stdin`, and
`POST/PUT /__admin/responses`). an empty queue falls back to the fixed `ok`
stream unless overridden by `--default-response` or `PUT /__admin/default`.

high-level spec (rendered to SSE or JSON):

```json
{
  "content": "hello",
  "reasoning": "let me think",
  "tool_calls": [],
  "finish_reason": "stop",
  "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2},
  "status": 200,
  "delay_ms": 0
}
```

`reasoning` and `reasoning_chunks` emit `reasoning_content` deltas before
content (joined in non-stream JSON). a raw spec bypasses rendering:

```json
{"raw_body": "data: {...}\n\ndata: [DONE]\n\n", "content_type": "text/event-stream", "status": 200}
```

`--consume-only-with-tools` (or behavior `consume_only_with_tools`) restricts
queue pops to tools-bearing, non-heartbeat chat requests.

## fault injection, timing, and validation

```json
{"chunks": ["one ", "two ", "three"], "chunk_delay_ms": 50}
{"tool_calls": [{"id": "c1", "type": "function", "index": 0, "function": {"name": "write", "arguments": "{\"path\": \"a.py\"}"}}], "tool_call_chunks": 8, "chunk_delay_ms": 50}
{"error": {"message": "rate limited", "type": "rate_limit_error"}, "status": 429}
{"content": "half a sente", "truncate": true}
{"content": "...", "hang_ms": 30000, "truncate": true}
```

- `chunks` / `tool_call_chunks` -- stream incremental content or tool-call
  argument deltas, paced by `chunk_delay_ms`.
- `error` -- return an OpenAI-style `{"error": {...}}` response (bare 200
  becomes 400), even for streaming requests.
- `truncate` -- close the socket without a finish frame or `[DONE]`.
- `hang_ms` -- hold the socket open after the last frame before closing.
- `--connect-delay-ms <n>` (behavior `connect_delay_ms`) -- delay every
  non-admin request before any bytes. a listening socket cannot simulate a TCP
  connect timeout; point clients at a black-hole address for that.
- `--validate-chat` (default off) -- reject chat requests missing `model`,
  `messages`, or a bearer `Authorization` header with 400/401 before popping the
  queue.
- `--reject-silent-audio` (default off) -- return 400 when transcription audio
  is silent.
- `--require-voice-consent` (default off) -- return 400 `consent_required` when
  `/v1/audio/speech` requests a non-preset voice without `consent_attestation`.
- `--context-window <n>` and `--chars-per-token <n>` (default off, 4
  chars/token) -- derive prompt usage from serialized `messages` and reject
  overflows with `context_length_exceeded` 400 before popping the queue.

## admin API

the `/__admin` namespace shares the port and is never captured.

| method | path | body | result |
|---|---|---|---|
| GET | /__admin/health | - | `{ok, captures, pending_responses, pending_probs}` |
| GET | /__admin/captures | - | `{captures: [{path, headers, body, audio}, ...]}` |
| POST | /__admin/reset | - | clear captures, voices, queues, and re-arm stall latch |
| GET | /__admin/responses | - | pending chat response queue |
| POST | /__admin/responses | spec or [spec] | append; `{ok, pending}` |
| PUT | /__admin/responses | [spec] | replace chat response queue |
| DELETE | /__admin/responses | - | clear chat response queue |
| GET | /__admin/default | - | chat fallback spec, or null when built-in |
| PUT | /__admin/default | spec | set empty-queue chat fallback |
| DELETE | /__admin/default | - | restore built-in `ok` fallback |
| GET | /__admin/probs | - | pending scoring queue (`llama.cpp` `/completion`) |
| POST | /__admin/probs | spec or [spec] | append; `{ok, pending}`, or 400 on unknown token |
| PUT | /__admin/probs | [spec] | replace scoring queue |
| DELETE | /__admin/probs | - | clear scoring queue |
| GET | /__admin/default_probs | - | scoring fallback, or null when built-in |
| PUT | /__admin/default_probs | spec | set empty-queue scoring answer |
| DELETE | /__admin/default_probs | - | restore built-in scoring answer |
| GET | /__admin/embeddings | - | pending embedding queue (`llama.cpp` `/embedding`) |
| POST | /__admin/embeddings | spec or [spec] | append; `{ok, pending}`, or 400 on non-numeric vector |
| PUT | /__admin/embeddings | [spec] | replace embedding queue |
| DELETE | /__admin/embeddings | - | clear embedding queue |
| GET | /__admin/default_embedding | - | embedding fallback, or null when derived |
| PUT | /__admin/default_embedding | spec | set empty-queue embedding answer |
| DELETE | /__admin/default_embedding | - | restore derived embedding answer |
| GET | /__admin/behavior | - | current behavior config |
| POST | /__admin/behavior | partial | merge behavior config |
| GET | /__admin/models | - | `{models: [...]}` |
| PUT | /__admin/models | [id], [object], or `{models:[...]}` | set model list |

## capture log and prefix cache

every non-admin request is captured as `{path, headers, body, audio}` and can be
mirrored as JSONL with `--log-file <path>` or `--log-stdout`.

chat captures include a `cache` report (`{"prompt_chars", "cached_chars",
"diverged"}`) measuring the longest shared prefix against earlier chat requests
(rendered tools first, then messages). `diverged` is `{"in": "tools"|"messages",
"index": n}` or null when the prompt only appends. `POST /__admin/reset` clears
earlier prompts.

## stall and heartbeat

`--stall-first-with-tools` delays the first tools-bearing, non-heartbeat chat
request by `--stall-seconds` (default 5), exempting requests containing
`--heartbeat-sentinel` (default `[heartbeat]`). the stall fires once until
`POST /__admin/reset`.

## Python test client

[clients/python/fakeopenai.py](../clients/python/fakeopenai.py) is a stdlib-only
Python client and process manager:

```python
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT.parent / "fake-openai" / "clients" / "python"))
import fakeopenai

if not fakeopenai.available():
    sys.exit(0)

with fakeopenai.FakeOpenAI("--consume-only-with-tools") as fake:
    fake.program([{"tool_calls": [...]}, {"content": "done"}])
    # point the app at fake.base_url (or fake.root_url for native routes)
    for cap in fake.chat_captures():
        assert not fakeopenai.is_heartbeat_request(cap["body"])
```

the binary auto-resolves to `target/release/fake-openai` (falling back to
`target/debug/fake-openai`; `FAKE_OPENAI_BIN` overrides). `make test-e2e` runs
the client self-test.

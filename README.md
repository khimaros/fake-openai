# fake-openai

a standalone, programmable OpenAI-compatible mock server for black-box testing agent harnesses.

![fake-openai CLI demo](docs/media/hero.png)

status: active | tags: ai, cli, testing

in-process test mocks hide real transport, config, and streaming bugs and lock tests to one language. `fake-openai` runs as a single static Rust binary over real HTTP/1.1, lets any harness script responses and faults through a live admin API, and captures every request for inspection.

## features

- **programmable chat queue**: script SSE or JSON completions, reasoning chunks, tool-call argument chunks, and raw bodies via startup file, stdin JSONL, or `/__admin/responses`.
- **fault, timing, and context simulation**: inject HTTP errors, truncated streams, per-chunk pacing, socket hangs, connect delays, request validation, and token-budget overflows.
- **request capture and prefix cache**: inspect every captured request over `/__admin/captures` or JSONL logs, including prompt-prefix cache divergence and transcription audio silence metrics.
- **audio, voices, and images**: deterministic PCM/SSE TTS (or WAV/PCM fixtures), multipart STT with silence detection, stateful voice enrolment, and real 1x1 PNG generation.
- **opt-in provider extensions**: keep default behavior plain OpenAI-compatible, or enable `--llamaswap` gateway prefixes, `--llamacpp` native scoring/embeddings, and `--gemini` interactions on demand.
- **stdlib Python client**: [clients/python/fakeopenai.py](clients/python/fakeopenai.py) manages process lifecycle and `/__admin` calls for black-box end-to-end test suites.

## quick start

install a prebuilt static binary with `reap` (or download an archive and `SHA256SUMS` from GitHub Releases):

```sh
reap install github.com/khimaros/fake-openai
fake-openai --version
fake-openai --port 0
```

point your client at the printed `base_url`:

```sh
export OPENAI_BASE_URL=http://127.0.0.1:<port>/v1
export OPENAI_API_KEY=test
curl -s "$OPENAI_BASE_URL/models"
```

## usage

```sh
# script responses from a json/jsonl file or live stdin
fake-openai --responses responses.json
printf '{"content":"first"}\n{"content":"second"}\n' | fake-openai --stdin

# inject slow streams, errors, or context-window overflow
curl -X POST http://127.0.0.1:<port>/__admin/responses \
  -d '{"chunks":["one ","two"],"chunk_delay_ms":50}'
fake-openai --context-window 2048 --validate-chat

# enable opt-in llama.cpp native scoring, embeddings, or gemini interactions
fake-openai --llamacpp --pooling last
fake-openai --gemini --transcript "hello world"

# inspect captures and reset state between scenarios
curl -s http://127.0.0.1:<port>/__admin/captures
curl -s -X POST http://127.0.0.1:<port>/__admin/reset
```

run `fake-openai --help` for the full flag list, and see [docs/reference.md](docs/reference.md) for endpoint contracts, response specs, the `/__admin` API table, and Python client examples.

## architecture

```text
HTTP/1.1 client  ->  tiny_http (thread/req)  ->  /__admin (control plane, uncaptured)
                                             ->  capture + JSONL log -> router -> handler
```

a single blocking `tiny_http` server spawns one thread per request sharing an `Arc<State>` (captures, FIFO queues for chat/scoring/embeddings, voice registry, and behavior flags). runtime dependencies are limited to `tiny_http` and `serde_json`.

caveats:
- a listening socket accepts connections immediately, so TCP connect timeouts cannot be simulated here (use an unreachable address instead).
- `--llamacpp` uses a 258-piece byte-level vocabulary (ASCII bytes plus BOS/EOS), so non-ASCII single-token labels are not modeled.
- non-OpenAI endpoint families (`--llamaswap`, `--llamacpp`, `--pooling`, `--gemini`) are off by default and omitted from 404 route listings until enabled.

## development

toolchains (`rust` and `python`) are pinned in [mise.toml](mise.toml):

```sh
mise install
make            # build target/release/fake-openai (--locked)
make lint       # cargo fmt --check, cargo check, clippy -D warnings
make test       # rust integration tests and release workflow checks
make test-e2e   # python client end-to-end conformance suite
make precommit  # full pre-commit gate
make media      # regenerate docs/media/hero.png via vhs
make release    # package dist/ tarball + SHA256SUMS
make clean-intermediates  # remove target/debug and build caches, keep release binary
```

see [REQUIREMENTS.md](REQUIREMENTS.md), [DESIGN.md](DESIGN.md), [ROADMAP.md](ROADMAP.md), [CONTRIBUTING.md](CONTRIBUTING.md), [docs/reference.md](docs/reference.md), and [LICENSE](LICENSE) (GPLv3).

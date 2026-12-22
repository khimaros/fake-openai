# deterministic toolchains from mise.toml when mise is available.
MISE := $(shell command -v mise 2>/dev/null)
RUN := $(if $(MISE),mise exec -- ,)
REMAP := --remap-path-prefix=$(CURDIR)=/src $(if $(HOME),--remap-path-prefix=$(HOME)=/build)

# what `make clean-build` takes: cargo's output, dist/, and python caches, which
# `make build` makes again offline. no clean-deps: crates live in ~/.cargo,
# shared with other repos.
CLEAN_PYCACHE := clients/python/__pycache__ tests/__pycache__ scripts/__pycache__
CLEAN_BUILD := target dist $(CLEAN_PYCACHE)
# `make clean-intermediates`: target less the files at the top of each
# release/ dir. the next build compiles every crate again.
CLEAN_INTERMEDIATES := target

build:
	RUSTFLAGS="$(REMAP)" $(RUN)cargo build --release --locked
.PHONY: build

lint:
	$(RUN)cargo fmt --check
	$(RUN)cargo check --locked
	$(RUN)cargo clippy --all-targets --locked -- -D warnings
.PHONY: lint

format:
	$(RUN)cargo fmt
.PHONY: format

test-release:
	$(RUN)python3 tests/test_release_workflow.py
.PHONY: test-release

test: test-release
	$(RUN)cargo test --locked
.PHONY: test

# end-to-end python client self-test against the built binary.
test-e2e: build
	$(RUN)python3 clients/python/test_fakeopenai.py
.PHONY: test-e2e

test-python: test-e2e
.PHONY: test-python

LEVEL ?= minor
VERSION ?=

bump:
	$(RUN)python3 scripts/bump.py --level "$(LEVEL)" $(if $(VERSION),--version "$(VERSION)")
.PHONY: bump

media: build
	$(RUN)vhs docs/media/hero.tape
.PHONY: media

release: build
	@set -eu; \
	ver="$$($(RUN)python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')"; \
	target="$$($(RUN)rustc -vV | awk '/^host:/{print $$2}')"; \
	name="fake-openai-v$${ver}-$${target}"; \
	rm -rf dist; \
	mkdir -p "dist/$${name}"; \
	cp target/release/fake-openai "dist/$${name}/"; \
	for f in LICENSE README.md; do [ -f "$$f" ] && cp "$$f" "dist/$${name}/"; done; \
	tar -C dist -czf "dist/$${name}.tar.gz" "$${name}"; \
	rm -rf "dist/$${name}"; \
	(cd dist && LC_ALL=C sha256sum fake-openai-* > SHA256SUMS); \
	echo "packaged dist/$${name}.tar.gz and dist/SHA256SUMS"
.PHONY: release

precommit: lint build test test-e2e
.PHONY: precommit

clean-build:
	rm -rf $(CLEAN_BUILD)
.PHONY: clean-build

clean-intermediates:
	for t in $(CLEAN_INTERMEDIATES); do [ ! -d $$t ] || { \
		find $$t -regextype posix-extended ! -type d ! -name CACHEDIR.TAG \
			\( -name '*.d' -o ! -regex "$$t/([^/]+/)?release/[^/]+" \) -delete && \
		find $$t -mindepth 1 -type d -empty -delete; } || exit 1; done
	rm -rf $(CLEAN_PYCACHE)
.PHONY: clean-intermediates

clean-deps:
.PHONY: clean-deps

clean: clean-build clean-deps
.PHONY: clean

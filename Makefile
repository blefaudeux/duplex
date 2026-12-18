SHELL := /bin/bash
export CARGO_HOME := $(CURDIR)/.local/cargo
export UV_CACHE_DIR := $(CURDIR)/.local/uv-cache
export UV_PYTHON_INSTALL_DIR := $(CURDIR)/.local/python
PREFIX ?= $(HOME)/.local
LINK = $(PREFIX)/bin/duplex

.PHONY: build test check integration install uninstall
build:
	./setup

test:
	cargo test --locked
	cargo fmt --check
	cargo clippy --locked --all-targets -- -D warnings

check:
	./duplex check

integration:
	dbus-run-session -- tests/pipewire.sh

# The executable resolves its own path to find private runtimes and models.
install: build
	mkdir -p "$(PREFIX)/bin"
	@if [[ "$$(readlink "$(LINK)")" != "$(CURDIR)/duplex" ]]; then ln -sT "$(CURDIR)/duplex" "$(LINK)"; fi

uninstall:
	@if [[ "$$(readlink "$(LINK)")" == "$(CURDIR)/duplex" ]]; then rm "$(LINK)"; fi

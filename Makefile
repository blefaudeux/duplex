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

BACKEND ?= npu
PARAKEET ?= 0
EXTENSION_UUID := duplex@blefaudeux.github.io
EXTENSION_ZIP := .local/extensions/$(EXTENSION_UUID).shell-extension.zip

.PHONY: extension install-extension uninstall-extension test-extension
extension:
	PARAKEET="$(PARAKEET)" bash gnome/pack.sh "$(BACKEND)"

install-extension:
	@if [[ "$(PARAKEET)" == 1 && "$(BACKEND)" == npu ]]; then \
		./setup --parakeet && ./duplex-npu check --model parakeet; \
	elif [[ "$(PARAKEET)" == 0 && "$(BACKEND)" == cpu ]]; then ./setup --cpu --turbo; \
	elif [[ "$(PARAKEET)" == 0 && "$(BACKEND)" == npu ]]; then ./setup --turbo; \
	else echo 'Use BACKEND=npu or cpu. PARAKEET=1 requires BACKEND=npu.' >&2; exit 2; fi
	$(MAKE) extension
	gnome-extensions install --force "$(EXTENSION_ZIP)"
	@gnome-extensions enable "$(EXTENSION_UUID)" || echo 'Enable Duplex in Extensions after signing in again.'
	@echo 'If the button is missing or you updated Duplex, log out and back in.'

uninstall-extension:
	gnome-extensions uninstall "$(EXTENSION_UUID)"

test-extension:
	@echo "Testing the GNOME panel with a simulated recorder (no audio or NPU access)"
	@bash tests/panel.sh npu
	@bash tests/panel.sh cpu

.PHONY: benchmark
benchmark:
	@for model in small large-v3-turbo; do \
		if [[ "$(BACKEND)" == cpu ]]; then \
			./duplex check --backend cpu --model "$$model" --language en || exit 1; \
		elif [[ "$(BACKEND)" == npu ]]; then \
			./duplex-npu check --model "$$model" --language en || exit 1; \
		else echo 'Use BACKEND=npu or BACKEND=cpu' >&2; exit 2; fi; \
	done

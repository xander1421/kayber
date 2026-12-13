.PHONY: rebuild native web serve

PORT ?= 8080

rebuild: native web

native:
	cargo build --locked --release -p keybr-app --bin keybr-rs

web:
	./web/build-web.sh

serve: web
	python3 -m http.server $(PORT) --bind 127.0.0.1 --directory dist

.PHONY: setup package appimage mac bench-model

setup:
	rustup target add wasm32-unknown-unknown
	@version=$$(awk '/^name = "wasm-bindgen"$$/ {getline; print $$3; exit}' Cargo.lock | tr -d '"'); \
	if [ "$$(wasm-bindgen --version 2>/dev/null)" != "wasm-bindgen $$version" ]; then \
		cargo install wasm-bindgen-cli --locked --version "=$$version"; \
	fi

ifeq ($(OS),Windows_NT)
package: windows
else
package:
	@case "$$(uname -s)" in \
	  Darwin) $(MAKE) mac ;; \
	  Linux) $(MAKE) appimage ;; \
	  *) echo "Packaging requires macOS, Windows or Linux" >&2; exit 1 ;; \
	esac
endif

appimage mac:
	bash packaging/$@.sh

bench-model:
	cargo run --release --locked -p keybr-engine --example model_bench

.PHONY: windows
windows: export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS := -C target-feature=+crt-static
windows:
	cargo $(if $(filter Windows_NT,$(OS)),,xwin) build --locked --release \
		--target x86_64-pc-windows-msvc -p keybr-app --bin keybr-rs

.PHONY: build install update arch
build install update: arch
	$(SUDO) pacman -U "$$(cat target/arch/package-path)"

SUDO ?= sudo
arch: native
	cargo test --locked --workspace
	@mkdir -p target/arch
	@export BUILDDIR="$(CURDIR)/target/arch" KEYBR_ROOT="$(CURDIR)" PKGDEST="$(CURDIR)/target/arch"; \
	cd target/arch && \
	cp ../../packaging/arch/PKGBUILD.worktree PKGBUILD && \
	makepkg --force --clean && makepkg --packagelist > package-path

.PHONY: staging staging-check promote
staging: web
	bash staging/run.sh

staging-check: web
	bash staging/run.sh check

promote:
	bash staging/promote.sh

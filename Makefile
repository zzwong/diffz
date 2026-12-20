.DEFAULT_GOAL := help

KACHE_VERSION := 2.4.0
# Executables survive cargo clean and are reusable by worktrees on this host.
# Lazy expansion keeps plain-Cargo targets independent of Kache setup.
KACHE_HOST = $(shell rustc -vV 2>/dev/null | sed -n 's/^host: //p')
KACHE_TOOL_HOME = $(if $(filter /%,$(firstword $(XDG_CACHE_HOME))),$(XDG_CACHE_HOME),$(HOME)/.cache)/diffz/tools
KACHE_ROOT = $(KACHE_TOOL_HOME)/kache/$(KACHE_VERSION)/$(KACHE_HOST)
KACHE_BIN = $(KACHE_ROOT)/bin/kache
# Make's abspath treats spaces as separators; let Python preserve a single path.
KACHE_ABS_BIN = $(shell python3 -c 'import os, sys; print(os.path.abspath(sys.argv[1]))' "$(KACHE_BIN)")
# Resolve these quoted paths in Python; Make's abspath splits checkout spaces.
KACHE_CONFIG := scripts/kache.toml
KACHE_RUNTIME = target/kache/$(KACHE_VERSION)
KACHE_SOCKET = $(KACHE_RUNTIME)/daemon.sock
KACHE_ENV = python3 scripts/run-kache.py --bin "$(KACHE_ABS_BIN)" --config "$(KACHE_CONFIG)" \
	--default-runtime "$(KACHE_RUNTIME)" --socket "$(KACHE_SOCKET)" --
# A Cargo target can still contain build-script launchers from a Kache build.
PLAIN_CARGO_ENV := RUSTC_WRAPPER= RUSTC_WORKSPACE_WRAPPER= KACHE_BUILD_SCRIPT_CACHE=0

# KACHE=0 selects regular Cargo for checks and development builds.
# RELEASE=1 selects the release profile, and BIN=FILE makes install-dev skip the build.
RELEASE ?= 0
KACHE ?= 1
ifeq ($(RELEASE),1)
DEV_PROFILE := --release
DEV_BIN := target/release/diffz
else
DEV_PROFILE :=
DEV_BIN := target/debug/diffz
endif
ifeq ($(KACHE),0)
DEV_KACHE :=
DEV_CARGO_ENV := $(PLAIN_CARGO_ENV)
else
DEV_KACHE := kache
DEV_CARGO_ENV = $(KACHE_ENV)
endif
# Relative XDG paths are ignored, as diffz itself does.
DEV_STATE_DIR ?= $(or $(filter /%,$(XDG_STATE_HOME)),$(HOME)/.local/state)/diffz-dev
DEFAULT_PREFIX := $(HOME)/.local
PREFIX ?= $(DEFAULT_PREFIX)
# XDG_DATA_HOME applies only to the default PREFIX, so PREFIX=/tmp/x keeps everything under it.
ifeq ($(PREFIX),$(DEFAULT_PREFIX))
DATADIR ?= $(or $(filter /%,$(XDG_DATA_HOME)),$(PREFIX)/share)
else
DATADIR ?= $(PREFIX)/share
endif
DEV_INSTALL_ENV := PREFIX="$(PREFIX)" DATADIR="$(DATADIR)" DEV_STATE_DIR="$(DEV_STATE_DIR)"

.PHONY: help kache build build-release build-plain check check-native package-macos \
	dev-build run install-dev uninstall-dev

help:
	@printf '%s\n' \
		'make build         Build diffz with local Kache' \
		'make build-release Build diffz with local Kache in release mode' \
		'make build-plain   Build diffz with regular Cargo' \
		'make check         Run core checks with local Kache' \
		'make check-native  Run native checks with local Kache' \
		'make package-macos Package the macOS DMG with local Kache' \
		'make run ARGS=...  Build and run diffz with development state' \
		'make install-dev   Install diffz-dev and a "Diffz (dev)" launcher (Diffz Dev.app on macOS)' \
		'make uninstall-dev Remove what install-dev installed' \
		'make help          List development commands' \
		'' \
		'check and check-native take KACHE=0 to run with regular Cargo.' \
		'run and install-dev take RELEASE=1, KACHE=0 (regular Cargo) and' \
		'DEV_STATE_DIR (default $$XDG_STATE_HOME/diffz-dev); install-dev and' \
		'uninstall-dev take absolute PREFIX (default ~/.local) and DATADIR paths' \
		'(macOS installs into APPLICATIONS_DIR, default ~/Applications);' \
		'install-dev takes BIN=FILE to install a binary that is already built.'

kache:
	@python3 scripts/bootstrap-kache.py --version "$(KACHE_VERSION)" \
		--host "$(KACHE_HOST)" --root "$(KACHE_ROOT)" --bin "$(KACHE_ABS_BIN)"

build: kache
	$(KACHE_ENV) cargo build --locked -p diffz

build-release: kache
	$(KACHE_ENV) cargo build --locked --release -p diffz

build-plain:
	$(PLAIN_CARGO_ENV) cargo build --locked -p diffz

check: $(DEV_KACHE)
	$(DEV_CARGO_ENV) bash scripts/check.sh core

check-native: $(DEV_KACHE)
	$(DEV_CARGO_ENV) bash scripts/check.sh native

package-macos: kache
	$(KACHE_ENV) bash scripts/package-macos.sh

dev-build: $(DEV_KACHE)
	$(DEV_CARGO_ENV) cargo build --locked $(DEV_PROFILE) -p diffz

# ARGS is expanded by the shell, so quote arguments containing spaces inside it. A later
# --state-dir in ARGS overrides this one. `diffz --doctor` accepts no other argument.
# --foreground keeps the window attached to the terminal, so its output and Ctrl-C work.
run: dev-build
	$(DEV_BIN) $(if $(filter --doctor,$(ARGS)),,--foreground --state-dir "$(DEV_STATE_DIR)") $(ARGS)

install-dev: $(if $(BIN),,dev-build)
	$(DEV_INSTALL_ENV) DEV_BIN="$(or $(BIN),$(DEV_BIN))" bash scripts/install-dev.sh install

uninstall-dev:
	$(DEV_INSTALL_ENV) bash scripts/install-dev.sh uninstall

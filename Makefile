# ORCAview build helpers (Linux / WSL). Run `make` to list the targets.
#
# The checkout often lives on a Windows drive (/mnt/c/...). Building there goes through
# the 9p protocol and is many times slower than on the Linux filesystem, and /tmp is a
# RAM disk, so when that is detected the artifacts go to a persistent Linux-native cache.
# Override with `CARGO_TARGET_DIR=/some/dir make ...`.

CARGO ?= cargo
PYTHON ?= python3
FILE ?= samples/butane.xyz
ROOT_DIR := $(patsubst %/,%,$(dir $(abspath $(lastword $(MAKEFILE_LIST)))))
INSTALL_DIR ?= $(HOME)/.local/bin

ifeq ($(strip $(CARGO_TARGET_DIR)),)
ifeq ($(filter /mnt/%,$(ROOT_DIR)),$(ROOT_DIR))
export CARGO_TARGET_DIR := $(HOME)/.cache/orcaview-target
endif
endif
TARGET_DIR := $(if $(strip $(CARGO_TARGET_DIR)),$(strip $(CARGO_TARGET_DIR)),$(ROOT_DIR)/target)

.DEFAULT_GOAL := help
.PHONY: help deps build release run run-release test install uninstall clean

help:
	@echo "ORCAview — make targets"
	@echo "  make deps                     install system packages inside WSL (Arch; asks for sudo)"
	@echo "  make build                    debug build of the workspace"
	@echo "  make release                  optimized build of orcaview-app"
	@echo "  make run [FILE=path]          debug build, then launch (default FILE=$(FILE))"
	@echo "  make run-release [FILE=path]  launch the optimized build"
	@echo "  make test                     cargo test --workspace, then the Python worker tests"
	@echo "  make install                  copy the optimized binary to $(INSTALL_DIR)"
	@echo "  make uninstall                remove it again"
	@echo "  make clean                    delete the build artifacts"
	@echo "Build artifacts: $(TARGET_DIR)"

deps:
	@bash scripts/wsl-deps.sh

build:
	cd "$(ROOT_DIR)" && $(CARGO) build --workspace

release:
	cd "$(ROOT_DIR)" && $(CARGO) build -p orcaview-app --release

run: build
	cd "$(ROOT_DIR)" && $(TARGET_DIR)/debug/orcaview-app "$(FILE)"

run-release: release
	cd "$(ROOT_DIR)" && $(TARGET_DIR)/release/orcaview-app "$(FILE)"

test:
	cd "$(ROOT_DIR)" && $(CARGO) test --workspace
	cd "$(ROOT_DIR)" && $(PYTHON) -m unittest discover -s python/orcaview_worker -t . -p "test_*.py"

install: release
	install -Dm755 $(TARGET_DIR)/release/orcaview-app $(INSTALL_DIR)/orcaview-app
	@command -v orcaview-app >/dev/null 2>&1 || echo "Note: add $(INSTALL_DIR) to your PATH (in ~/.bashrc: export PATH=\$$HOME/.local/bin:\$$PATH)"
	@echo "Installed $(INSTALL_DIR)/orcaview-app — launch from Windows with scripts\\orcaview.cmd"

uninstall:
	rm -f $(INSTALL_DIR)/orcaview-app

clean:
	cd "$(ROOT_DIR)" && $(CARGO) clean

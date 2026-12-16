# moos — minimal OS, RV64G + AArch64 + x86_64
#
# This Makefile only bootstraps dhallx + duild and forwards every other target
# to duild, which renders build/<variant>/build.ninja from configs/*.dhall.
#
#   make                            build every variant in VARIANTS
#   make CONFIG=aarch64-qemu run    single-variant focus
#   make test                       build every variant, then lit + cargo
#   make clean                      remove build/
CONFIG ?= rv64-qemu
# variants = every configs/variants/<name>.dhall
VARIANTS ?= $(basename $(notdir $(wildcard configs/variants/*.dhall)))

# focus a single variant when CONFIG is given on the command line
ifeq ($(origin CONFIG),command line)
VARIANTS := $(CONFIG)
endif

.DEFAULT_GOAL := all

# host LLVM toolchain, overridable from the environment
LLVM_PREFIX ?= /opt/homebrew/opt/llvm
LLVM_BUILD ?= $(abspath $(CURDIR)/../llvm-project/build/rel+deb)

# ---- bootstrap: dhallx (in-tree Dhall) + duild (the build system) ----
DHALLX_DIR := $(CURDIR)/build/dhallx
DHALLX := $(DHALLX_DIR)/debug/dhall
DHALLX_SRC := $(wildcard dhallx/*.rs) dhallx/Cargo.toml dhallx/Cargo.lock

dhallx: $(DHALLX)
$(DHALLX): $(DHALLX_SRC)
	CARGO_TARGET_DIR=$(DHALLX_DIR) cargo build --manifest-path dhallx/Cargo.toml

DUILD_DIR := $(CURDIR)/build/duild
DUILD := $(DUILD_DIR)/release/duild
DUILD_SRC := $(wildcard utils/duild/*.rs) utils/duild/Cargo.toml \
             utils/duild/Cargo.lock $(wildcard utils/duild/*.dhall) $(DHALLX_SRC)

duild: $(DUILD)
$(DUILD): $(DUILD_SRC)
	CARGO_TARGET_DIR=$(DUILD_DIR) cargo build --release --manifest-path utils/duild/Cargo.toml

DUILD_RUN := $(DUILD) --root $(CURDIR)

# Stock Homebrew QEMU has an all-black cocoa window on macOS 26+; prefer the
# patched ~/dev/qemu build when present unless QEMU is set.
ifeq ($(CONFIG),aarch64-qemu)
_PATCHED_QEMU_ARCH := aarch64
else ifeq ($(CONFIG),rv64-qemu)
_PATCHED_QEMU_ARCH := riscv64
else ifeq ($(CONFIG),x86_64-qemu)
_PATCHED_QEMU_ARCH := x86_64
endif
ifneq ($(wildcard $(HOME)/dev/qemu/build-cocoa/qemu-system-$(_PATCHED_QEMU_ARCH)),)
QEMU ?= $(HOME)/dev/qemu/build-cocoa/qemu-system-$(_PATCHED_QEMU_ARCH)
endif
export QEMU

# duild passes this on to ninja, which otherwise uses one job per host core.
JOBS ?= 4
export JOBS

# ---- build ----
all: $(addprefix build-,$(VARIANTS))
build-%: duild
	$(DUILD_RUN) build configs/variants/$*.dhall

# ---- test: the one target that cannot be a duild target ----
# The lit suite covers every variant at once (tests/host boots the aarch64
# kernel), so it needs ALL variants built, not just CONFIG.
test test-lit: duild
	@for v in $(VARIANTS); do \
		echo "== building $$v =="; \
		$(DUILD_RUN) build configs/variants/$$v.dhall all host fs-fixtures || exit 1; \
	done
	$(DUILD_RUN) build configs/variants/$(CONFIG).dhall $(if $(filter test-lit,$@),test-lit,test)

# ---- forwarder: every other target is a duild target ----
# Driven off MAKECMDGOALS: a `%:` pattern rule would also match the bootstrap's
# own prerequisites, which make reports as a circular dependency on `duild`.

# the fb wasm apps (snake, gol) are only exercised on aarch64
SNAKE_CONFIG ?= aarch64-qemu
snake snake-vnc snake-curses gol gol-vnc gol-curses: duild
	@$(DUILD_RUN) build configs/variants/$(SNAKE_CONFIG).dhall $@

# `make run-interactive-rv64` == `make CONFIG=rv64-qemu run-interactive`
run-interactive-rv64 run-interactive-aarch64 run-interactive-x86_64: duild
	@$(DUILD_RUN) build configs/variants/$(patsubst run-interactive-%,%-qemu,$@).dhall run-interactive

KNOWN := all test test-lit clean clean-all compile-commands dhallx duild \
         snake snake-vnc snake-curses gol gol-vnc gol-curses \
         run-interactive-rv64 run-interactive-aarch64 run-interactive-x86_64
FORWARD := $(filter-out $(KNOWN),$(MAKECMDGOALS))
ifneq ($(FORWARD),)
.PHONY: $(FORWARD)
# dhallx too: fmt-dhall uses the in-tree `dhall --format`
$(FORWARD): duild dhallx
	@$(DUILD_RUN) build configs/variants/$(CONFIG).dhall $@
endif

# ---- housekeeping ----
# duild writes build/<id>/compile_commands.json; the root file is a symlink to
# the focused variant's, so it is always fresh
compile-commands: duild
	$(DUILD_RUN) compdb configs/variants/$(CONFIG).dhall

# clean drops every variant, every host tool and the bootstrap binaries;
# clean-all also drops the generated test fixtures
clean:
	rm -rf $(CURDIR)/build

clean-all: clean
	rm -rf $(CURDIR)/tests/fixture/bin $(CURDIR)/tests/fat32/fixtures \
	       $(CURDIR)/tests/fat16/fixtures $(CURDIR)/tests/ext2/fixtures

.PHONY: all test clean clean-all compile-commands dhallx duild

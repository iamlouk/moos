# moos — minimal OS, RV64G + AArch64 + x86_64
#
# The build is duild (utils/duild): configs/variants/<id>.dhall renders
# build/<id>/build.ninja and ninja executes it. This Makefile is ONLY the
# bootstrap (dhallx + duild) plus a forwarder — every other target is a duild
# target, so `make size` is `duild build configs/variants/<CONFIG>.dhall size`
# and `make snake` (or `make gol`) is the same with the app target. `make help`
# lists them.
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

# host LLVM toolchain — a property of the build host, overridable from the
# environment. The per-variant dhall configs carry the rest.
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

# stock Homebrew QEMU on macOS 26+ has an all-black cocoa window (main GCD
# queue never drains under [NSApp run]); ~/dev/qemu build-cocoa carries the
# ui/cocoa.m CFRunLoopPerformBlock fix (branch cocoa-tahoe-fix). Prefer it when
# present for this arch — `make QEMU=...` still overrides. Exported so the run
# rules' `${QEMU:-<schema default>}` picks it up.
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

# ---- build ----
all: $(addprefix build-,$(VARIANTS))
build-%: duild
	$(DUILD_RUN) build configs/variants/$*.dhall

# ---- test: the one target that cannot be a duild target ----
# The lit suite covers every variant at once (incl. tests/host, which boots
# build/aarch64-qemu/moosk), so it needs ALL variants built — not just CONFIG —
# otherwise a stale aarch64 kernel binary silently runs old code.
# Everything after that is duild's: `test` = test-lit + test-cargo.
test test-lit: duild
	@for v in $(VARIANTS); do \
		echo "== building $$v =="; \
		$(DUILD_RUN) build configs/variants/$$v.dhall all host fs-fixtures || exit 1; \
	done
	$(DUILD_RUN) build configs/variants/$(CONFIG).dhall $(if $(filter test-lit,$@),test-lit,test)

# ---- forwarder: every other target is a duild target ----
# size, disasm, headers, symbols, analyze, tidy, lldb, loc, fmt, fmt-check,
# run, run-interactive, gdb, snake, snake-vnc, snake-curses, gol, gol-vnc,
# gol-curses, fs-fixtures, ...
#
# This is driven off MAKECMDGOALS rather than a `%:` pattern rule: a catch-all
# pattern would also match the bootstrap's own prerequisites (utils/duild/*.rs
# and friends), which make then reports as a circular dependency on `duild`.

# the fb wasm apps (snake, gol) are only exercised on aarch64, so they do not
# follow CONFIG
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
# dhallx too: the fmt-dhall target formats with the in-tree `dhall --format`
$(FORWARD): duild dhallx
	@$(DUILD_RUN) build configs/variants/$(CONFIG).dhall $@
endif

# ---- housekeeping ----
# duild writes build/<id>/compile_commands.json at render time; the root file
# is a symlink to the focused variant's, so it is always fresh
compile-commands: duild
	$(DUILD_RUN) compdb configs/variants/$(CONFIG).dhall

# clean drops the whole build/ tree: every variant, every host tool and the
# dhallx/duild bootstrap binaries. clean-all also drops the generated test
# fixtures (tests/fixture/bin is written by the per-variant user builds).
clean:
	rm -rf $(CURDIR)/build

clean-all: clean
	rm -rf $(CURDIR)/tests/fixture/bin $(CURDIR)/tests/fat32/fixtures \
	       $(CURDIR)/tests/fat16/fixtures $(CURDIR)/tests/ext2/fixtures

.PHONY: all test clean clean-all compile-commands dhallx duild

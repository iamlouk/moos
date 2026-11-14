# moos — minimal OS, RV64G + AArch64 + x86_64
#
# dev loop:
#   make                            build ALL variants in VARIANTS
#   make CONFIG=aarch64-qemu run    single-variant focus
#   make test                       build ALL variants + test deps, then lit + cargo suites
#   make test CONFIG=rv64-qemu      test one variant only
#
# The build itself is duild (utils/duild): configs/variants/<id>.dhall renders
# build/<id>/build.ninja and ninja executes it. This Makefile is the bootstrap
# (dhallx + duild), the host CLI tools, the interactive QEMU targets and the
# test driver.
CONFIG ?= rv64-qemu
# variants = every configs/variants/<name>.dhall
VARIANTS ?= $(basename $(notdir $(wildcard configs/variants/*.dhall)))

# focus a single variant when CONFIG is given on the command line
ifeq ($(origin CONFIG),command line)
VARIANTS := $(CONFIG)
endif

BUILD := $(CURDIR)/build/$(CONFIG)
.DEFAULT_GOAL := all

# bash + pipefail: recipes piping through tee (snake*) must not mask QEMU's
# exit status behind tee's 0
SHELL := /bin/bash
.SHELLFLAGS := -o pipefail -c

# host LLVM toolchain (not part of the per-variant dhall configs — this is a
# property of the build host, overridable from the environment)
LLVM_PREFIX ?= /opt/homebrew/opt/llvm
LLVM_BUILD ?= $(abspath $(CURDIR)/../llvm-project/build/rel+deb)
LLVM_BINDIR := $(LLVM_PREFIX)/bin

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
# ui/cocoa.m CFRunLoopPerformBlock fix (branch cocoa-tahoe-fix).  Prefer it
# when present for this arch — `make QEMU=...` still overrides.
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

# per-variant make variables the build graph does not carry: the interactive
# QEMU invocation (QEMU/QEMUFLAGS/VSERIALFLAGS) and the host tools the
# Makefile drives directly (CLANG_FORMAT, HOST_CXX). Generated from the same
# dhall config duild builds from (configs/vars.dhall); make re-execs after
# rebuilding it.
include $(BUILD)/vars.mk
$(BUILD)/vars.mk: configs/vars.dhall configs/variants/$(CONFIG).dhall $(DUILD)
	@mkdir -p $(BUILD)
	$(DUILD_RUN) text configs/vars.dhall '(./configs/variants/$(CONFIG).dhall).config' > $@

# ---- build (duild) ----
# every variant builds into build/<id>/; `all` = kernel + dtb + user binaries
all: build

build: $(addprefix build-,$(VARIANTS))
build-%: duild
	$(DUILD_RUN) build configs/variants/$*.dhall

dtb: $(addprefix dtb-,$(VARIANTS))
dtb-%: duild
	$(DUILD_RUN) build configs/variants/$*.dhall dtb

user: $(addprefix user-,$(VARIANTS))
user-%: duild
	$(DUILD_RUN) build configs/variants/$*.dhall user

# ---- host CLI tools (variant-independent, cargo) ----
# wasm — the nostd Rust wasm engine (wasm/ crate), built with cargo into
# build/wasm; the host CLI tool is build/wasm/debug/moos-wasm.
WASM_DIR := $(CURDIR)/build/wasm
WASM_BIN := $(WASM_DIR)/debug/moos-wasm
WASM_SRC := $(wildcard wasm/*.rs wasm/arch/*.rs) wasm/Cargo.toml \
            wasm/cbindgen.toml

wasm: $(WASM_BIN)
$(WASM_BIN): $(WASM_SRC)
	CARGO_TARGET_DIR=$(WASM_DIR) cargo build --manifest-path wasm/Cargo.toml

# fs — the generic nostd Rust FS crate (lib/fs, fat32 now, ext2 later),
# built with cargo into build/fs; the host CLI tool is build/fs/debug/moos-fs
# (FUSE-mounts a .img via macFUSE).
FS_DIR := $(CURDIR)/build/fs
FS_BIN := $(FS_DIR)/debug/moos-fs
FS_SRC := $(wildcard lib/fs/*.rs lib/fs/fat32/*.rs) lib/fs/Cargo.toml \
          lib/fs/cbindgen.toml

fs: $(FS_BIN)
$(FS_BIN): $(FS_SRC)
	CARGO_TARGET_DIR=$(FS_DIR) cargo build --manifest-path lib/fs/Cargo.toml

# ---- interactive boot ----
# second shell telnets to localhost:4545 (rv64) / 4546 (arm64) / 4547 (x86_64)
run: build
	$(QEMU) $(QEMUFLAGS) $(VSERIALFLAGS)

# interactive boot WITH the test dtb + the 9p share carrying the
# userspace bins (duild links them into tests/fixture/bin/<arch>/):
#   make run-interactive-rv64      -> ls, cat hello.txt, run /bin/rv64/tests
run-interactive: build
	$(QEMU) $(QEMUFLAGS) -dtb $(BUILD)/moos.dtb \
	  -fsdev local,id=fsdev0,path=tests/fixture,security_model=none \
	  -device virtio-9p-device,fsdev=fsdev0,mount_tag=share

run-interactive-rv64:
	$(MAKE) CONFIG=rv64-qemu run-interactive
run-interactive-aarch64:
	$(MAKE) CONFIG=aarch64-qemu run-interactive
run-interactive-x86_64:
	$(MAKE) CONFIG=x86_64-qemu run-interactive

# play snake in a QEMU GUI window (aarch64 virt): the virtio-gpu scanout is
# the cocoa display, arrow keys typed in the QEMU window reach the guest via
# virtio-keyboard; -append auto-runs the wasm snake via /chosen/bootargs.
# Single CPU: SMP key-event timing is racy for the interactive game.
# NOTE: on macOS 26+ the stock Homebrew QEMU cocoa backend shows an all-black
# window. The QEMU wildcard above prefers ~/dev/qemu/build-cocoa (branch
# cocoa-tahoe-fix: main-runloop dispatch, app activation, full-image blit)
# when built — with it, plain `make snake` works on this machine; without it,
# fall back to `make snake-vnc` + a third-party VNC client.
snake:
	$(MAKE) CONFIG=aarch64-qemu snake-aarch64

snake-aarch64: build
	$(QEMU) $(subst -nographic,-display cocoa -serial stdio,$(subst -smp 4,-smp 1,$(QEMUFLAGS))) \
	  -dtb $(BUILD)/moos.dtb -append "run-wasm /bin/snake-wasm.wasm" \
	  -fsdev local,id=fsdev0,path=tests/fixture,security_model=none \
	  -device virtio-9p-device,fsdev=fsdev0,mount_tag=share \
	  -monitor unix:$(BUILD)/snake-mon.sock,server=on,wait=off \
	  2>&1 | tee $(BUILD)/snake.log
# debug the GUI window from another terminal, e.g.:
#   echo 'screendump /tmp/snake.ppm' | nc -U $(BUILD)/snake-mon.sock

# snake via VNC (works on macOS 26+ where cocoa is broken): serve the
# virtio-gpu scanout over VNC, connect with a third-party VNC client to
# 127.0.0.1:5900 (macOS Screen Sharing on 26+ refuses no-auth connections;
# use TigerVNC/RealVNC/Chicken instead). Arrow keys in the VNC window reach
# the guest via virtio-keyboard.
snake-vnc:
	$(MAKE) CONFIG=aarch64-qemu snake-vnc-aarch64

snake-vnc-aarch64: build
	$(QEMU) $(subst -nographic,-display none -vnc 127.0.0.1:0 -serial stdio,$(subst -smp 4,-smp 1,$(QEMUFLAGS))) \
	  -dtb $(BUILD)/moos.dtb -append "run-wasm /bin/snake-wasm.wasm" \
	  -fsdev local,id=fsdev0,path=tests/fixture,security_model=none \
	  -device virtio-9p-device,fsdev=fsdev0,mount_tag=share \
	  -monitor unix:$(BUILD)/snake-mon.sock,server=on,wait=off \
	  2>&1 | tee $(BUILD)/snake.log
#   then: vncviewer 127.0.0.1:5900   (or any VNC client)
# debug the display from another terminal, e.g.:
#   echo 'screendump /tmp/snake.ppm' | nc -U $(BUILD)/snake-mon.sock

# curses variant: renders the virtio-gpu scanout as ANSI graphics directly in
# this terminal (no separate window); arrow keys typed here reach the guest
# via virtio-keyboard. Serial goes to a log file to avoid clobbering curses.
snake-curses:
	$(MAKE) CONFIG=aarch64-qemu snake-curses-aarch64

snake-curses-aarch64: build
	$(QEMU) $(subst -nographic,-display curses -serial file:$(BUILD)/snake-serial.log,$(subst -smp 4,-smp 1,$(QEMUFLAGS))) \
	  -dtb $(BUILD)/moos.dtb -append "run-wasm /bin/snake-wasm.wasm" \
	  -fsdev local,id=fsdev0,path=tests/fixture,security_model=none \
	  -device virtio-9p-device,fsdev=fsdev0,mount_tag=share \
	  -monitor unix:$(BUILD)/snake-mon.sock,server=on,wait=off

# terminal 1: make gdb   — QEMU suspended, gdbstub on localhost:1234
# terminal 2: make lldb
gdb: build
	$(QEMU) $(QEMUFLAGS) -s -S

lldb:
	$(LLVM_BINDIR)/lldb $(BUILD)/moosk -o 'gdb-remote localhost:1234'

# ---- inspection ----
size: build
	$(LLVM_BINDIR)/llvm-size $(BUILD)/moosk

disasm: build
	$(LLVM_BINDIR)/llvm-objdump -d --no-show-raw-insn $(BUILD)/moosk

headers: build
	$(LLVM_BINDIR)/llvm-readelf -hl $(BUILD)/moosk

symbols: build
	$(LLVM_BINDIR)/llvm-nm $(BUILD)/moosk

# clang static analyzer over the kernel sources (malloc checker picks up the
# ownership_* attrs in moosk/attrs.h); flags come from the variant's
# compile_commands.json, so this analyzes exactly what duild compiles
analyze: build
	python3 utils/analyze-run.py build/$(CONFIG)/compile_commands.json $(LLVM_BINDIR)/clang

# clang-tidy over everything in compile_commands.json (kernel + user).
# One invocation PER FILE (utils/tidy-run.py also rewrites each entry's
# relative -I flags against the entry directory, so the lib/moosk entries
# compile correctly): batching mis-handles same-named headers across
# different include roots (kernel/moosk.h vs lib/moosk/moosk.h).
TIDY := /opt/homebrew/opt/llvm/bin/clang-tidy
# mooskid: custom clang-tidy plugin (utils/clang-tidy-mooskid/) with the
# mooskid-mouk-no-block-context check, enabled by default in .clang-tidy.
TIDY_PLUGIN := $(CURDIR)/build/tidy-plugin/mooskid-tidy.so
tidy-plugin: $(TIDY_PLUGIN)
$(TIDY_PLUGIN): utils/clang-tidy-mooskid/mooskid-tidy.cc
	$(MAKE) -C utils/clang-tidy-mooskid OUT=$(CURDIR)/build/tidy-plugin LLVM_PREFIX=$(LLVM_PREFIX)
tidy: tidy-plugin build
	python3 utils/tidy-run.py build/$(CONFIG)/compile_commands.json $(TIDY) $(TIDY_PLUGIN)

# clangd etc: duild writes build/<id>/compile_commands.json per variant; the
# root file is the concatenation of all of them (one entry per file, the
# first variant in VARIANTS wins for shared sources)
compile-commands: duild
	$(DUILD_RUN) compdb $(addprefix configs/variants/,$(addsuffix .dhall,$(VARIANTS)))

# fat32 test fixture images: GENERATED (not committed) by the fs CLI's
# hidden mkfs/write/mkdir helpers; tests/fat32 lit tests consume them.
FS_FIXTURES := tests/fat32/fixtures/basic.img tests/ext2/fixtures/basic.img
fs-fixtures: $(FS_FIXTURES)
tests/fat32/fixtures tests/ext2/fixtures:
	mkdir -p $@
tests/fat32/fixtures/basic.img: $(FS_BIN) | tests/fat32/fixtures
	$(FS_BIN) mkfs $@ 64
	$(FS_BIN) write $@ /HELLO.TXT "Hello, FAT32!"
	$(FS_BIN) mkdir $@ /DOCS
	$(FS_BIN) write $@ /DOCS/A.TXT aaaa
tests/ext2/fixtures/basic.img: $(FS_BIN) | tests/ext2/fixtures
	$(FS_BIN) mkfs-ext2 $@
	$(FS_BIN) write $@ /hello.txt "Hello, ext2!"
	$(FS_BIN) mkdir $@ /docs
	$(FS_BIN) write $@ /docs/a.txt aaaa

# ---- test harness ----
# lit.cfg.py + utils/ runners load configs/variants/*.dhall via duild
# (utils/dhallconf.py shells out to `duild config`, see `make duild`)

# user binaries land in tests/fixture/bin/<arch>/ (served by the 9p share)
# all lit/FileCheck tests live under tests/ (per-area subdirs); the host-CLI
# suites (tests/wasm, tests/dhallx, tests/fat32) are ALSO runnable per crate
# via `cargo test` (one #[test] lit driver in each cli.rs). Unit tests only:
# cargo test --lib, so the lit suites are not run twice here.
LIT := $(abspath $(LLVM_BUILD)/bin/llvm-lit)
LIT_FLAGS ?= -v
# discovered lit test count (for the phase banner), via lit itself so it
# always matches what the suite below actually runs
LIT_TEST_COUNT = $$(($(LIT) --show-tests tests/ 2>/dev/null || true) | grep -c '::')

# make test runs three phases, each with a banner; a failure in any phase
# aborts immediately (fail fast — a build error never reaches the test run):
#   1. build ALL variants + test deps (sub-make, see test-build)
#   2. the whole lit/FileCheck suite, per-test PASS/FAIL via $(LIT_FLAGS)
#   3. the cargo unit suites of the Rust crates (--lib only: their lit
#      suites already ran in phase 2)
test:
	@echo '== building variants: $(VARIANTS) + host tools + fixtures =='
	$(MAKE) --no-print-directory test-build
	@echo "== lit suite ($(LIT_TEST_COUNT) tests) =="
	MOOS_WASM_BIN=$(WASM_BIN) DHALL_BIN=$(DHALLX) FAT32_BIN=$(FS_BIN) \
	  DUILD_BIN=$(DUILD) MOOS_LLVM_BIN=$(abspath $(LLVM_BUILD)/bin) \
	  MOOS_HOST_CXX=$(HOST_CXX) $(LIT) $(LIT_FLAGS) tests/
	@echo '== cargo suites (wasm dhallx fs duild, --lib) =='
	CARGO_TARGET_DIR=$(WASM_DIR) cargo test --lib --manifest-path wasm/Cargo.toml
	CARGO_TARGET_DIR=$(DHALLX_DIR) cargo test --lib --manifest-path dhallx/Cargo.toml
	CARGO_TARGET_DIR=$(FS_DIR) cargo test --lib --manifest-path lib/fs/Cargo.toml
	CARGO_TARGET_DIR=$(DUILD_DIR) cargo test --lib --manifest-path utils/duild/Cargo.toml
	@echo "== make test PASSED: lit $(LIT_TEST_COUNT) tests + cargo wasm/dhallx/fs/duild =="

# everything phases 2-3 of `make test` need, built for EVERY variant in
# VARIANTS (not just the default CONFIG): dhallx, duild, the host CLI tools,
# the fs fixture images, and per-variant kernels, device trees and user bins
test-build: dhallx duild wasm fs fs-fixtures $(addprefix build-,$(VARIANTS))

# Every hand-written C/C++ file in the tree. deps/ is vendored and stays
# untouched; build/ is generated.
FMT_DIRS := kernel lib user utils/clang-tidy-mooskid
# Rust crates that are ours (dhallx/dhall-lang is a submodule, wasm/wasi and
# wasm/wasmspec are submodules too — cargo fmt only walks the crate's own
# module tree, so they are safe).
FMT_CRATES := dhallx wasm lib/fs utils/duild

fmt: fmt-cxx fmt-rust
fmt-check: fmt-check-cxx fmt-check-rust

fmt-cxx:
	@test -x $(CLANG_FORMAT) || \
		{ echo "fmt-cxx: CLANG_FORMAT=$(CLANG_FORMAT) is not executable" >&2; exit 1; }
	find $(FMT_DIRS) \( -name '*.cc' -o -name '*.hh' -o -name '*.h' \) -print0 | \
		xargs -0 $(CLANG_FORMAT) -i

fmt-check-cxx:
	@test -x $(CLANG_FORMAT) || \
		{ echo "fmt-check-cxx: CLANG_FORMAT=$(CLANG_FORMAT) is not executable" >&2; exit 1; }
	find $(FMT_DIRS) \( -name '*.cc' -o -name '*.hh' -o -name '*.h' \) -print0 | \
		xargs -0 $(CLANG_FORMAT) --dry-run --Werror

fmt-rust:
	@for c in $(FMT_CRATES); do \
		echo "  fmt $$c"; \
		(cd $$c && cargo fmt) || exit 1; \
	done

fmt-check-rust:
	@for c in $(FMT_CRATES); do \
		echo "  fmt-check $$c"; \
		(cd $$c && cargo fmt --check) || exit 1; \
	done

clean: duild
	$(DUILD_RUN) clean configs/variants/$(CONFIG).dhall

clean-all:
	rm -rf $(CURDIR)/build $(CURDIR)/tests/fixture/bin $(CURDIR)/tests/fat32/fixtures $(CURDIR)/tests/ext2/fixtures

# Lists numbers of lines of code
loc:
	tokei \
		--exclude wasm/wasi \
		--exclude wasm/wasmspec \
		--exclude tests \
		--exclude build \
		--compact \
		--sort code

.PHONY: all build dtb user run run-interactive run-interactive-rv64 \
          run-interactive-aarch64 run-interactive-x86_64 snake snake-aarch64 \
          snake-vnc snake-vnc-aarch64 snake-curses snake-curses-aarch64 \
          compile-commands analyze tidy tidy-plugin gdb lldb size disasm \
          headers symbols test test-build fmt fmt-check fmt-cxx fmt-rust \
          fmt-check-cxx fmt-check-rust clean clean-all loc \
          dhallx duild wasm fs fs-fixtures

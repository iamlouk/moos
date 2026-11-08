# moos — minimal OS, RV64G + AArch64 + x86_64
#
# dev loop:
#   make                    build + dtb + test ALL targets in TARGETS
#   make CONFIG=aarch64-qemu run    single-target focus
#   make test CONFIG=rv64-qemu      test one target only
CONFIG ?= rv64-qemu
# targets = every configs/targets/<name>.dhall
TARGETS ?= $(basename $(notdir $(wildcard configs/targets/*.dhall)))

# focus a single target when CONFIG is given on the command line
ifeq ($(origin CONFIG),command line)
TARGETS := $(CONFIG)
endif

BUILD := $(CURDIR)/build/$(CONFIG)
.DEFAULT_GOAL := all

# host LLVM toolchain (not part of the per-target dhall configs — this is a
# property of the build host, overridable from the environment)
LLVM_PREFIX ?= /opt/homebrew/opt/llvm
LLVM_BUILD ?= $(abspath $(CURDIR)/../llvm-project/build/rel+deb)

# dhallx — the in-tree Dhall implementation (dhallx/), built with cargo into
# build/dhallx; replaces the external `dhall` binary everywhere
DHALLX_DIR := $(CURDIR)/build/dhallx
DHALLX := $(DHALLX_DIR)/debug/dhall
DHALLX_SRC := $(wildcard dhallx/*.rs) dhallx/Cargo.toml dhallx/Cargo.lock

dhallx: $(DHALLX)
$(DHALLX): $(DHALLX_SRC)
	CARGO_TARGET_DIR=$(DHALLX_DIR) cargo build --manifest-path dhallx/Cargo.toml

# per-target make vars: $(BUILD)/config.mk is GENERATED from the dhall
# config by `dhallx --text` (see configs/mk.dhall; make re-execs after
# rebuilding an included makefile)
include $(BUILD)/config.mk
$(BUILD)/config.mk: configs/targets/$(CONFIG).dhall configs/base.dhall configs/schema.dhall configs/mk.dhall $(DHALLX)
	@mkdir -p $(BUILD)
	printf './configs/mk.dhall ./configs/targets/$(CONFIG).dhall\n' | $(DHALLX) --text > $@

# generated kernel config macros from the same dhall config (`dhallx --text`)
$(BUILD)/config.def: configs/targets/$(CONFIG).dhall configs/base.dhall configs/schema.dhall configs/def.dhall $(DHALLX)
	@mkdir -p $(BUILD)
	printf './configs/def.dhall ./configs/targets/$(CONFIG).dhall\n' | $(DHALLX) --text > $@


KERNELARGS := CC='$(CC)' CXX='$(CXX)' LD='$(LD)' OBJCOPY='$(OBJCOPY)' OBJDUMP='$(OBJDUMP)' \
              READELF='$(READELF)' SIZE='$(SIZE)' NM='$(NM)' STRIP='$(STRIP)' \
              ARCH='$(ARCH)' ARCHFLAGS='$(ARCHFLAGS)' \
              LDARCHFLAGS='$(LDARCHFLAGS)' MOOSK_DEBUG='$(MOOSK_DEBUG)' \
              COMMON_CXXFLAGS='$(COMMON_CXXFLAGS)' \
              CONFIG='$(CONFIG)' \
              BUILD='$(BUILD)' \
              SRC_EXTRA='$(SRC_EXTRA)' \
              DHALLX='$(DHALLX)'

all: $(addprefix all-,$(TARGETS))

all-%:
	$(MAKE) CONFIG=$* build

# guest user-space: lib/moosk support library + user/ programs
user: $(addprefix user-,$(TARGETS))

user-%:
	$(MAKE) CONFIG=$* user-build

user-build:
	$(MAKE) -C lib/moosk CC='$(CC)' CXX='$(CXX)' AR='$(AR)' ARCHFLAGS='$(ARCHFLAGS)' \
	  BUILD='$(BUILD)' \
	  COMMON_CXXFLAGS='$(COMMON_CXXFLAGS)'
	$(MAKE) -C user CC='$(CC)' CXX='$(CXX)' LD='$(LD)' ARCH='$(ARCH)' \
	  ARCHFLAGS='$(ARCHFLAGS)' \
	  LDARCHFLAGS='$(LDARCHFLAGS)' BUILD='$(BUILD)' \
	  COMMON_CXXFLAGS='$(COMMON_CXXFLAGS)'

build:
	$(MAKE) -C kernel $(KERNELARGS)

# boot dtb: the dts is GENERATED from the dhall config (configs/dts.dhall),
# then compiled with Linux's dtc
$(BUILD)/moos.dts: configs/targets/$(CONFIG).dhall configs/base.dhall configs/schema.dhall configs/dts.dhall $(DHALLX)
	@mkdir -p $(dir $@)
	printf './configs/dts.dhall ./configs/targets/$(CONFIG).dhall\n' | $(DHALLX) --text > $@

$(BUILD)/moos.dtb: $(BUILD)/moos.dts
	@mkdir -p $(dir $@)
	$(DTC) -I dts -O dtb -o $@ $<

dtb: $(BUILD)/moos.dtb

dtb-all: $(addprefix dtb-,$(TARGETS))

dtb-%:
	$(MAKE) CONFIG=$* dtb

# interactive boot: second shell telnets to localhost:4545 (rv64) / 4546 (arm64)
run: build
	$(QEMU) $(QEMUFLAGS) $(VSERIALFLAGS)

# interactive boot WITH the test dtb + the 9p share carrying the
# userspace bins (make user-build links them into test/fixture/bin/):
#   make run-interactive-rv64      -> ls, cat hello.txt, run /bin/rv64/tests
run-interactive: build dtb user-build
	$(QEMU) $(QEMUFLAGS) -dtb $(BUILD)/moos.dtb \
	  -fsdev local,id=fsdev0,path=test/fixture,security_model=none \
	  -device virtio-9p-device,fsdev=fsdev0,mount_tag=share

run-interactive-rv64:
	$(MAKE) CONFIG=rv64-qemu run-interactive
# host-side wasm tool (test-moosk-wasm): validate/dump/run wasm modules
# natively + run official wast2json test scripts (wasm/wasmspec)
wasm-tool:
	$(MAKE) -C wasm host


run-interactive-aarch64:
	$(MAKE) CONFIG=aarch64-qemu run-interactive

run-interactive-x86_64:
	$(MAKE) CONFIG=x86_64-qemu run-interactive

# compile_commands.json for clangd etc: compiledb(1) parses a make
# dry run (-n -B: never executes, every command printed). compiledb
# keeps ONE entry per file, last seen wins — arm64 runs first so the
# rv64 flags (the primary target) win the shared sources.
# (bear's preload does not survive Apple's signed make on macOS.)
compile-commands:
	compiledb -n make -B all-aarch64-qemu user-aarch64-qemu \
	  all-rv64-qemu user-rv64-qemu

# clang-tidy over everything in compile_commands.json (kernel + user).
# One invocation PER FILE: batching all files into a single clang-tidy
# process mis-handles same-named headers across different include
# roots (kernel/moosk.h vs lib/moosk/moosk.h).
TIDY := /opt/homebrew/opt/llvm/bin/clang-tidy
TIDY_FILES := $(shell python3 utils/tidy_files.py compile_commands.json)
tidy: compile-commands
	printf '%s\n' $(TIDY_FILES) | xargs -P 8 -n 1 $(TIDY) -p . --quiet

# terminal 1: make gdb   — QEMU suspended, gdbstub on localhost:1234
# terminal 2: make lldb
gdb: build
	$(QEMU) $(QEMUFLAGS) -s -S

lldb:
	$(LLDB) $(BUILD)/moosk -o 'gdb-remote localhost:1234'

size disasm headers symbols: build
	$(MAKE) -C kernel $(KERNELARGS) $@

# ---- test harness ----
# lit.cfg.py + utils/ runners load configs/*.dhall directly via dhallx
# (utils/dhallconf.py shells out to the dhallx binary, see `make dhallx`)

# user binaries land in test/fixture/bin/<arch>/ (served by the 9p share)
test: dhallx wasm-tool $(addprefix all-,$(TARGETS)) $(addprefix dtb-,$(TARGETS)) user
	$(LLVM_BUILD)/bin/llvm-lit -v test/
	DHALL_BIN=$(DHALLX) DHALL_LLVM_BIN=$(abspath $(LLVM_BUILD)/bin) $(LLVM_BUILD)/bin/llvm-lit -v dhallx/tests/lit

analyze:
	$(MAKE) -C kernel analyze $(KERNELARGS)

fmt:
	find kernel wasm include lib -name '*.cc' -o -name '*.hh' -o -name '*.h' 2>/dev/null | \
		grep -v -E 'wasm/(wasi|wasmspec)/' | \
		xargs $(LLVM_BINDIR)/clang-format -i

# TODO: The default clean target should, like the default all target, clean everything.
clean:
	$(MAKE) -C kernel BUILD='$(BUILD)' clean

clean-all:
	rm -rf $(CURDIR)/build $(CURDIR)/test/fixture/bin

# Lists numbers of lines of code
loc:
	tokei \
		--exclude wasm/wasi \
		--exclude wasm/wasmspec \
		--exclude test \
		--exclude build \
		--compact \
		--sort code

.PHONY: all user build dtb dtb-all run run-interactive run-interactive-rv64 \
          run-interactive-aarch64 run-interactive-x86_64 compile-commands analyze \
          tidy gdb lldb size disasm headers symbols test fmt clean clean-all loc dhallx

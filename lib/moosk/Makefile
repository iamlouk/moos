# lib/moosk — user-space support library (libmoosk.a)
CC     ?= cc
CXX    ?= clang
AR     ?= ar
BUILD  ?= ../build
ARCHFLAGS ?= --target=riscv64-unknown-elf

# -Wthread-safety (enforced via -Werror in COMMON_CXXFLAGS): the MOOSK_*
# lock annotations in moosk/attrs.hh are shared with the kernel, so the
# userspace lib is analyzed with the same pass
# -MMD -MP: header dependencies. Without them a change to moosk.hh (which
# is header-only for everything but the six .cc files below) never rebuilt
# libmoosk.a, so every user app silently kept linking the old inline code.
COMMON_LIB := $(ARCHFLAGS) -Og -Wthread-safety -MMD -MP \
              -I.. -I.
CXXFLAGS := $(COMMON_CXXFLAGS) $(COMMON_LIB)

.DEFAULT_GOAL := all

OBJS := $(BUILD)/lib/string.o $(BUILD)/lib/userio.o $(BUILD)/lib/alloc.o \
         $(BUILD)/lib/provider.o $(BUILD)/lib/printf.o $(BUILD)/lib/new.o

# flags stamp: rebuild all objects when the compile flags change (see
# user/Makefile for why — stale ABI objects otherwise survive config edits)
$(BUILD)/lib-flags.stamp: $(BUILD)/config.mk
	@mkdir -p $(BUILD)
	@printf '%s' '$(CXXFLAGS) $(ARCHFLAGS)' | cmp -s - $@ || \
	  printf '%s' '$(CXXFLAGS) $(ARCHFLAGS)' > $@

all: $(BUILD)/lib/libmoosk.a

$(OBJS): $(BUILD)/lib-flags.stamp

$(BUILD)/lib/libmoosk.a: $(OBJS)
	$(AR) rcs $@ $^

$(BUILD)/lib/%.o: %.cc
	@mkdir -p $(dir $@)
	$(CXX) $(CXXFLAGS) -c $< -o $@

-include $(OBJS:.o=.d)

clean:
	rm -rf $(BUILD)

.PHONY: all clean

# lib/moosk — user-space support library (libmoosk.a)
CC     ?= cc
CXX    ?= clang
AR     ?= ar
BUILD  ?= ../build
ARCHFLAGS ?= --target=riscv64-unknown-elf

COMMON_LIB := $(ARCHFLAGS) -Og \
              -I.. -I.
CXXFLAGS := $(COMMON_CXXFLAGS) $(COMMON_LIB)

OBJS := $(BUILD)/lib/string.o $(BUILD)/lib/userio.o $(BUILD)/lib/alloc.o \
         $(BUILD)/lib/provider.o $(BUILD)/lib/printf.o $(BUILD)/lib/new.o

all: $(BUILD)/lib/libmoosk.a

$(BUILD)/lib/libmoosk.a: $(OBJS)
	$(AR) rcs $@ $^

$(BUILD)/lib/%.o: %.cc
	@mkdir -p $(dir $@)
	$(CXX) $(CXXFLAGS) -c $< -o $@

clean:
	rm -rf $(BUILD)

.PHONY: all clean

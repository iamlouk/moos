# configs/rv64-qemu.mk — RISC-V QEMU virt (TCG)
include configs/common.mk

ARCH        := rv64
ARCHFLAGS   := --target=riscv64-unknown-elf \
               -march=rv64imafdc_zicsr_zifencei_zba_zbb_zbc_zbs \
               -mabi=lp64 -mcmodel=medany
LDARCHFLAGS := -m elf64lriscv --no-relax

# machine (imafdc + B bundle, soft lp64 kernel ABI, S-mode+MMU on the CPU)
# default bios = OpenSBI fw_dynamic: hart enters moosk at 0x80200000 in S-mode
QEMU         ?= qemu-system-riscv64
QEMUFLAGS    := -machine virt -cpu rv64,zba=true,zbb=true,zbc=true,zbs=true \
                -smp 1 -nographic -kernel $(BUILD)/moosk

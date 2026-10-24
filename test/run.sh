#!/bin/sh
# moosk QEMU test runner: shell commands on stdin, one line at a time
# (paced, no uart fifo overrun). Input must end with 'bye' or 'poweroff',
# which makes moosk exit QEMU cleanly via the sifive test device.
# QEMU flags mirror configs/default.mk — keep in sync.
DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
KERNEL="$DIR/../build/moosk"
(
    sleep 0.5 # let moosk boot + init uart before first input byte
    while IFS= read -r line; do
        printf '%s\n' "$line"
        sleep 0.2
    done
    cat
) | qemu-system-riscv64 \
    -machine virt -cpu rv64,zba=true,zbb=true,zbc=true,zbs=true \
    -smp 1 -nographic -bios none -kernel "$KERNEL" "$@"

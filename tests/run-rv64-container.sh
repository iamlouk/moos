#!/bin/sh
# tests/run-rv64-container.sh: run a command inside the alpine-dev container
# under qemu-riscv64 with the riscv64 sysroot.
# Usage: ./tests/run-rv64-container.sh <command> [args...]
DIR="$(cd "$(dirname "$0")/.." && pwd)"
PARENT="$(cd "$DIR/.." && pwd)"

# Ensure container system is running
container system status >/dev/null 2>&1 || container system start

# If binfmt not registered in container, register it
cat << 'EOF' | container machine run -n alpine-dev --root -i /bin/sh >/dev/null 2>&1
mount -t binfmt_misc binfmt_misc /proc/sys/fs/binfmt_misc 2>/dev/null || true
if [ ! -f /proc/sys/fs/binfmt_misc/qemu-riscv64 ]; then
  echo ':qemu-riscv64:M::\x7f\x45\x4c\x46\x02\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x02\x00\xf3\x00:\xff\xff\xff\xff\xff\xff\xff\x00\xff\xff\xff\xff\xff\xff\xff\xff\xfe\xff\xff\xff:/usr/bin/qemu-riscv64:POCF' > /proc/sys/fs/binfmt_misc/register 2>/dev/null || true
fi
EOF

# Run the command with QEMU_LD_PREFIX inside container
exec container machine run -n alpine-dev -i -- env QEMU_LD_PREFIX=/opt/riscv64-rootfs "$@"

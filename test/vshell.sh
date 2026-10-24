#!/bin/sh
# Second-shell test runner: boots moosk with a virtconsole port on a
# unique UNIX socket (no port clashes between parallel tests), drives
# it with nc, prints boot log + port log.
#
# usage: vshell.sh <arch> [extra qemu args...]
DIR=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT="$DIR/.."

ARCH=$1
shift
[ -n "$ARCH" ] || { echo "vshell.sh: arch argument missing" >&2; exit 1; }

ENVF="$ROOT/build/testenv"
line=$(grep "^$ARCH|" "$ENVF" 2>/dev/null) || {
    echo "vshell.sh: no testenv entry for '$ARCH'" >&2; exit 1
}
QEMU=$(printf '%s\n' "$line" | cut -d'|' -f2)
FLAGS=$(printf '%s\n' "$line" | cut -d'|' -f3)

SOCK=$(mktemp -u /tmp/moosk-vs.XXXXXX)
LOG=$(mktemp /tmp/moosk-vshell.XXXXXX)
PLOG=$(mktemp /tmp/moosk-port.XXXXXX)

"$QEMU" $FLAGS "$@" \
    -chardev socket,id=vs0,path="$SOCK",server=on,wait=on \
    -device virtio-serial-device -device virtconsole,chardev=vs0 \
    > "$LOG" 2>&1 &
QPID=$!

# wait for the socket, then for the guest to probe the port
for i in $(seq 1 50); do [ -S "$SOCK" ] && break; sleep 0.1; done
sleep 0.5

# pace the input: the second shell comes up before the boot shell
# finished the 9p auto-mount, so give the mount a moment before the
# run command (and between commands, like test/run.sh does)
( printf 'hello\n'; sleep 7;
  printf 'run /bin/%s/tests hello\n' "$ARCH"; sleep 6;
  printf 'bye\n'; sleep 3 ) | nc -U "$SOCK" > "$PLOG" 2>&1

sleep 0.5
kill "$QPID" 2>/dev/null
wait "$QPID" 2>/dev/null
cat "$LOG" "$PLOG"
rm -f "$SOCK" "$LOG" "$PLOG"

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

# -share <dir>: per-test 9p share (tests copy %S/fixture to %T/fs).
SHARE=""
ARGS=""
want=""
for a in "$@"; do
    if [ -n "$want" ]; then
        SHARE="$a"
        want=""
        continue
    fi
    case "$a" in
    -share) want="1" ;;
    *) ARGS="$ARGS $a" ;;
    esac
done
[ -n "$SHARE" ] || { echo "vshell.sh: -share <dir> missing" >&2; exit 1; }

case "$ARCH" in
x86_64) V9DEV=virtio-9p-pci,disable-legacy=on; VSDEV=virtio-serial-pci,disable-legacy=on ;;
*) V9DEV=virtio-9p-device; VSDEV=virtio-serial-device ;;
esac

SOCK=$(mktemp -u /tmp/moosk-vs.XXXXXX)
LOG=$(mktemp /tmp/moosk-vshell.XXXXXX)
PLOG=$(mktemp /tmp/moosk-port.XXXXXX)

"$QEMU" $FLAGS $ARGS \
    -fsdev local,id=fsdev0,path=$SHARE,security_model=none \
    -device $V9DEV,fsdev=fsdev0,mount_tag=share \
    -chardev socket,id=vs0,path="$SOCK",server=on,wait=on \
    -device $VSDEV -device virtconsole,chardev=vs0 \
    > "$LOG" 2>&1 &
QPID=$!

# wait for the socket, then for the guest to probe the port
for i in $(seq 1 50); do [ -S "$SOCK" ] && break; sleep 0.1; done
sleep 0.5

# guest-reactive pacing: send a command once a marker appeared in a
# log, bounded; returns 1 on timeout (caller proceeds -> FileCheck
# reports the missing output as a FAIL, not a lit TIMEOUT)
wait_log() { # <file> <pattern> <tenths>
    i=0
    while [ "$i" -lt "$3" ]; do
        grep -q "$2" "$1" 2>/dev/null && return 0
        sleep 0.1
        i=$((i + 1))
    done
    return 1
}

# pace the input against the guest's actual progress: the second
# shell (and the 9p mount) must be up before 'run' — fixed sleeps
# hang or lose input under parallel-lit load
( wait_log "$LOG" 'moosk: shell' 300 || exit 0
  printf 'hello\n'
  wait_log "$PLOG" 'moosk: hello world' 100 || exit 0
  printf 'run /bin/%s/tests hello\n' "$ARCH"
  wait_log "$PLOG" 'Hello from user!' 200 || exit 0
  printf 'bye\n'
  # keep stdin open so nc stays connected long enough to capture the
  # 'moosk: bye' reply (nc half-closes on EOF and may drop the reply)
  sleep 3
  wait_log "$PLOG" 'moosk: bye' 100
) | nc -U "$SOCK" > "$PLOG" 2>&1

sleep 0.5
kill "$QPID" 2>/dev/null
# TERM then KILL after a grace period: an unresponsive guest (hvf
# spin) must not hang the whole lit run; wait is bounded by the kills
for i in $(seq 1 20); do kill -0 "$QPID" 2>/dev/null || break; sleep 0.2; done
kill -9 "$QPID" 2>/dev/null
wait "$QPID" 2>/dev/null
cat "$LOG" "$PLOG"
rm -f "$SOCK" "$LOG" "$PLOG"

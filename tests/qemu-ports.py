#!/usr/bin/env python3
"""Shared host-port allocation for the QEMU lit helpers.

A lit test whose QEMU argv names a fixed host port collides with every other
copy of the suite running at the same time (two worktrees, two `lit` runs), so
each helper binds port 0 and asks the kernel which port it got:

  - an echo server binds the socket and KEEPS it (no window where another
    process could take the port),
  - a QEMU hostfwd port cannot be held open, so it is bound once, released and
    handed straight to QEMU; QEMU then fails loudly with EADDRINUSE rather than
    silently testing against somebody else's server.

RUN lines spell the ports as `{port}` (the echo server the guest connects to)
and `{hostfwd}` (QEMU's host-side forward); the helper substitutes them in the
QEMU argv, in the guest input and in a .wat source before assembling it.
"""
import re
import socket
import sys
import threading

ECHO_PLACEHOLDER = "{port}"
HOSTFWD_PLACEHOLDER = "{hostfwd}"

_PLACEHOLDER = re.compile(r"\{[a-z]+\}")


def die(msg):
    """Fail the lit test with one clear line on stderr, never a traceback."""
    print("{}: {}".format(sys.argv[0], msg), file=sys.stderr)
    raise SystemExit(2)


def _listener():
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        srv.bind(("127.0.0.1", 0))
        srv.listen(8)
    except OSError as e:
        srv.close()
        die("cannot bind a loopback TCP socket: {}".format(e))
    return srv


class EchoServer:
    """A TCP echo server whose ephemeral port stays bound for the whole test."""

    def __init__(self):
        self.sock = _listener()
        self.port = self.sock.getsockname()[1]
        threading.Thread(target=self._serve, daemon=True).start()

    def _serve(self):
        while True:
            try:
                conn, _ = self.sock.accept()
            except OSError:
                return
            threading.Thread(target=self._handle, args=(conn,), daemon=True).start()

    @staticmethod
    def _handle(conn):
        with conn:
            while True:
                try:
                    data = conn.recv(4096)
                except OSError:
                    return
                if not data:
                    return
                try:
                    conn.sendall(data)
                except OSError:
                    return


def free_port(what):
    """An ephemeral loopback port, released so QEMU can bind it."""
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    except OSError as e:
        die("cannot find a free loopback port for {}: {}".format(what, e))
    finally:
        s.close()
    return port


def substitute(args, ports):
    """Replace `{name}` placeholders in an argv list; leftovers are an error."""
    out = []
    for a in args:
        for name, value in ports.items():
            a = a.replace("{" + name + "}", str(value))
        left = _PLACEHOLDER.findall(a)
        if left:
            die(
                "unknown placeholder {} in {!r} (known: {})".format(
                    ", ".join(left),
                    a,
                    ", ".join("{" + n + "}" for n in sorted(ports)),
                )
            )
        out.append(a)
    return out


def substitute_text(text, ports, what="guest input"):
    """`substitute` per line, so a bad placeholder names the line it is on."""
    out = []
    for i, line in enumerate(text.splitlines(keepends=True), start=1):
        unknown = [p for p in _PLACEHOLDER.findall(line) if p[1:-1] not in ports]
        if unknown:
            die(
                "{} line {}: unknown placeholder {} in {!r} (known: {})".format(
                    what,
                    i,
                    ", ".join(unknown),
                    line.rstrip(),
                    ", ".join("{" + n + "}" for n in sorted(ports)),
                )
            )
        for name, value in ports.items():
            line = line.replace("{" + name + "}", str(value))
        out.append(line)
    return "".join(out)


def require_ports_in(text, ports, usage):
    """Every port the helper picked must appear in the RUN line: a RUN line that
    forgot a placeholder would silently use a stale fixed port."""
    for name in ports:
        if "{" + name + "}" not in text:
            die(
                "{} never uses the {} placeholder it must substitute".format(
                    usage, "{" + name + "}"
                )
            )

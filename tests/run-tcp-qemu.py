#!/usr/bin/env python3
"""run-tcp-qemu.py <qemu-runner...> — lit helper for tests/kernel/tcp.test and
tests/kernel/sock.test.

Starts a TCP echo server on an ephemeral 127.0.0.1 port (QEMU slirp maps the
guest's 10.0.2.2 to the host loopback, so the guest can reach it), then runs the
given qemu runner (utils/run-qemu.py ...) as a child. The chosen port is spelled
`{port}` and substituted in the runner argv and in the guest input, so the RUN
line stays a simple pipe and no fixed port can collide with another lit run:

  printf '...\\nnet tcp connect 10.0.2.2 {port}\\n' | \\
    python3 %S/../run-tcp-qemu.py %{qemu-arm64} -netdev user,... | %{FileCheck} %s
"""
import importlib.util
import os
import subprocess
import sys


def _load(name: str, filename: str):
    """qemu-ports.py has a hyphen (repo naming rule), so load it by path."""
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), filename)
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


ports = _load("qemu_ports", "qemu-ports.py")


def main() -> int:
    if not sys.argv[1:]:
        ports.die("need a qemu runner command (utils/run-qemu.py <arch> ...)")
    echo = ports.EchoServer()
    chosen = {"port": echo.port}
    guest_input = sys.stdin.read()
    ports.require_ports_in(" ".join(sys.argv[1:]) + guest_input, chosen, __file__)
    qemu_argv = ports.substitute(sys.argv[1:], chosen)
    # the guest input is piped in (it carries the port); the child's stdout is
    # inherited, so `printf | ... | FileCheck` stays a plain pipe
    return subprocess.run(
        qemu_argv, input=ports.substitute_text(guest_input, chosen).encode()
    ).returncode


if __name__ == "__main__":
    sys.exit(main())

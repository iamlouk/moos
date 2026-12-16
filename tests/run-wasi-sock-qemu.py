#!/usr/bin/env python3
"""run-wasi-sock-qemu.py [--wat <in.wat> --wasm <out.wasm>] <qemu-runner...> —
lit helper for tests/kernel/wasm/wasi-sockets.wat.

Two host peers for the guest's wasi:sockets TCP test, both on ephemeral ports:
  - an echo server on 127.0.0.1:`{port}` for the guest's OUTBOUND leg (slirp
    maps the guest-visible 10.0.2.2 to host loopback, same as tcp.test);
  - a client for the INBOUND leg: QEMU runs with
    hostfwd=tcp:127.0.0.1:`{hostfwd}`-:2223, so connecting to that host port
    reaches the guest's listen socket on 10.0.2.15:2223. The client is started
    exactly once, as soon as the guest's "sock-listening" marker has been seen
    (buffered scan, so a marker split across reads still matches) — no fixed
    sleeps. It sends "wasi-ping" and checks the echo.

`{port}`/`{hostfwd}` are substituted in the QEMU argv, in the guest input and
in the .wat source; with `--wat/--wasm` the helper assembles that source with
`wat2wasm` first, because the module bakes the outbound port into its code.

The runner's stdin/stdout are forwarded, so the RUN line stays a simple pipe
into FileCheck; the client's verdict line is printed after the guest stream.
"""
import importlib.util
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading

PING = b"wasi-ping"


def _load(name: str, filename: str):
    """qemu-ports.py has a hyphen (repo naming rule), so load it by path."""
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), filename)
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


ports = _load("qemu_ports", "qemu-ports.py")


def host_client(port: int, out: list, done: threading.Event) -> None:
    # bounded retry: the marker-gated start should make the first try work,
    # but under host load the guest's listen socket may lag a beat
    conn = None
    for _ in range(50):
        try:
            conn = socket.create_connection(("127.0.0.1", port), timeout=2)
            break
        except OSError:
            continue
    if conn is None:
        out.append("host-client-fail: connect\n")
        done.set()
        return
    try:
        conn.sendall(PING)
        # read the echo back before closing: an immediate shutdown() would
        # deliver data+FIN together and the guest's reply can be lost in
        # the CloseWait transition
        conn.settimeout(5)
        data = b""
        while len(data) < len(PING):
            chunk = conn.recv(len(PING) - len(data))
            if not chunk:
                break
            data += chunk
        out.append("host-client-ok\n" if data == PING else "host-client-fail: echo\n")
    except OSError:
        out.append("host-client-fail: io\n")
    finally:
        conn.close()
        done.set()


def assemble_wat(wat: str, wasm_out: str, chosen: dict) -> None:
    wat2wasm = shutil.which("wat2wasm")
    if not wat2wasm:
        ports.die("wat2wasm is not on PATH (needed to build {})".format(wat))
    with open(wat) as f:
        source = ports.substitute_text(f.read(), chosen, what=wat)
    # temp file next to the output, so the wasm keeps its own directory
    with tempfile.NamedTemporaryFile(
        "w", dir=os.path.dirname(os.path.abspath(wasm_out)), suffix=".wat", delete=False
    ) as f:
        f.write(source)
        generated = f.name
    try:
        r = subprocess.run([wat2wasm, generated, "-o", wasm_out], capture_output=True, text=True)
    finally:
        os.unlink(generated)
    if r.returncode != 0:
        ports.die("wat2wasm {} failed: {}".format(wat, r.stderr.strip()))


def main() -> int:
    argv = sys.argv[1:]
    wat = wasm_out = None
    if argv[:1] == ["--wat"]:
        if len(argv) < 5 or argv[2] != "--wasm":
            ports.die("--wat needs <in.wat> --wasm <out.wasm> and a qemu runner")
        wat, wasm_out, argv = argv[1], argv[3], argv[4:]
    if not argv:
        ports.die("need a qemu runner command (utils/run-qemu.py <arch> ...)")

    echo = ports.EchoServer()
    chosen = {"port": echo.port, "hostfwd": ports.free_port("QEMU hostfwd")}
    guest_input = sys.stdin.read()
    ports.require_ports_in(
        " ".join(argv) + guest_input + (open(wat).read() if wat else ""), chosen, __file__
    )
    qemu_argv = ports.substitute(argv, chosen)
    if wat:
        assemble_wat(wat, wasm_out, chosen)

    qemu = subprocess.Popen(
        qemu_argv,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
    )
    client_out = []
    client_done = threading.Event()

    def feed_guest() -> None:
        try:
            qemu.stdin.write(ports.substitute_text(guest_input, chosen).encode())
            qemu.stdin.flush()
            qemu.stdin.close()
        except BrokenPipeError:
            pass

    threading.Thread(target=feed_guest, daemon=True).start()

    client_started = False
    seen = b""
    for raw in qemu.stdout:
        sys.stdout.write(raw.decode(errors="replace"))
        sys.stdout.flush()
        seen += raw
        if not client_started and b"sock-listening" in seen:
            client_started = True
            threading.Thread(
                target=host_client,
                args=(chosen["hostfwd"], client_out, client_done),
                daemon=True,
            ).start()
    qemu.wait()
    if client_started:
        # a client that never reports is a test failure, not a silent pass
        if not client_done.wait(timeout=30):
            client_out.append("host-client-fail: timeout\n")
    for chunk in client_out:
        sys.stdout.write(chunk)
        sys.stdout.flush()
    return qemu.returncode


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""run-wasi-sock-qemu.py <connect-port> <hostfwd-port> <qemu-runner...> — lit
helper for tests/kernel/wasm/wasi-sockets.wat.

Two host peers for the guest's wasi:sockets TCP test, both deterministic:
  - an echo server on 127.0.0.1:<connect-port> for the guest's OUTBOUND leg
    (slirp maps the guest-visible 10.0.2.2 to host loopback, same as
    tcp.test);
  - a client for the INBOUND leg: QEMU runs with
    hostfwd=tcp:127.0.0.1:<hostfwd-port>-:2223, so connecting to the host
    port reaches the guest's listen socket on 10.0.2.15:2223. The client is
    started exactly once, as soon as the guest's "sock-listening" marker has
    been seen (buffered scan, so a marker split across reads still matches) —
    no fixed sleeps. It sends "wasi-ping" and checks the echo.

The runner's stdin/stdout are forwarded, so the RUN line stays a simple pipe
into FileCheck; the client's verdict line is printed after the guest stream.

  printf '...' | python3 %S/../../run-wasi-sock-qemu.py 18084 12324 \\
    %{qemu-arm64} -netdev user,id=n0,hostfwd=tcp:127.0.0.1:12324-:2223 \\
    -device virtio-net-device,netdev=n0 -dtb %{dtb-arm64} -share %t.fs | %{FileCheck} %s
"""
import socket
import subprocess
import sys
import threading

PING = b"wasi-ping"


def echo_server(port: int) -> None:
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", port))
    srv.listen(4)

    def handle(conn: socket.socket) -> None:
        with conn:
            while True:
                try:
                    data = conn.recv(4096)
                except OSError:
                    return
                if not data:
                    return
                conn.sendall(data)

    def serve() -> None:
        while True:
            try:
                conn, _ = srv.accept()
            except OSError:
                return
            threading.Thread(target=handle, args=(conn,), daemon=True).start()

    threading.Thread(target=serve, daemon=True).start()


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


def main() -> int:
    if len(sys.argv) < 4:
        sys.exit(
            "run-wasi-sock-qemu.py: need <connect-port> <hostfwd-port> and a qemu runner"
        )
    connect_port = int(sys.argv[1])
    hostfwd_port = int(sys.argv[2])
    echo_server(connect_port)

    qemu = subprocess.Popen(sys.argv[3:], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    client_out = []
    client_done = threading.Event()

    def feed_guest() -> None:
        # the RUN line's printf piped stdin: forward to qemu, close at EOF
        for line in sys.stdin:
            try:
                qemu.stdin.write(line.encode())
                qemu.stdin.flush()
            except BrokenPipeError:
                break
        try:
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
                target=host_client, args=(hostfwd_port, client_out, client_done),
                daemon=True,
            ).start()
    qemu.wait()
    if client_started:
        client_done.wait(timeout=30)
    for chunk in client_out:
        sys.stdout.write(chunk)
        sys.stdout.flush()
    return qemu.returncode


if __name__ == "__main__":
    sys.exit(main())

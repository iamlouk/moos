#!/usr/bin/env python3
"""run-tcp-qemu.py <port> <qemu-runner...> — lit helper for tests/kernel/tcp.test.

Starts a TCP echo server on 127.0.0.1:<port> (QEMU slirp maps the guest's
10.0.2.2 to the host loopback, so the guest can reach it), then runs the
given qemu runner (utils/run-qemu.py ...) as a child with inherited
stdin/stdout, so the RUN line stays a simple pipe:

  printf '...' | python3 %S/../run-tcp-qemu.py 18080 %{qemu-rv64} -netdev ... | %{FileCheck} %s
"""
import socket
import subprocess
import sys
import threading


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


def main() -> int:
    if len(sys.argv) < 3:
        sys.exit("run-tcp-qemu.py: need <port> and a qemu runner command")
    echo_server(int(sys.argv[1]))
    # stdin/stdout are inherited, so the printf | ... | FileCheck pipe works
    return subprocess.run(sys.argv[2:]).returncode


if __name__ == "__main__":
    sys.exit(main())

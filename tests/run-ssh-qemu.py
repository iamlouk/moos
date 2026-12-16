#!/usr/bin/env python3
"""run-ssh-qemu.py <cmd> <qemu-runner...> — lit helper for
tests/kernel/ssh.test.

QEMU runs with slirp user networking + hostfwd (host 127.0.0.1:`{hostfwd}` ->
guest 10.0.2.15:2222, the port the guest `sshd` command listens on). The port is
an ephemeral one the helper picks and substitutes, so two lit runs cannot
collide on it. The runner's stdin/stdout are forwarded, so the RUN line stays a
simple pipe into FileCheck:

  printf 'net addr 10.0.2.15 10.0.2.2\\nsshd 2222\\nbye\\n' | \\
    python3 %S/../run-ssh-qemu.py 'moosk-echo' %{qemu-arm64} \\
      -netdev user,id=n0,hostfwd=tcp:127.0.0.1:{hostfwd}-:2222 \\
      -device virtio-net-device,netdev=n0 -dtb %{dtb-arm64} | %{FileCheck} %s

Deterministic, no fixed sleeps: the host ssh client is started exactly once,
as soon as the guest's "sshd: listening" line has been seen (buffered scan, so
a marker split across reads still matches). The client's output is printed
after the guest stream, so FileCheck ordering is deterministic. Input
pacing is prompt-gated by the qemu runner itself.
"""
import importlib.util
import os
import subprocess
import sys
import tempfile
import threading

ASKPASS = "#!/bin/sh\necho moos\n"


def _load(name: str, filename: str):
    """qemu-ports.py has a hyphen (repo naming rule), so load it by path."""
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), filename)
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


ports = _load("qemu_ports", "qemu-ports.py")


def main() -> int:
    if len(sys.argv) < 3:
        sys.exit("run-ssh-qemu.py: need <cmd> and a qemu runner command")
    cmd = sys.argv[1]
    hostport = ports.free_port("the guest sshd hostfwd")
    ports.require_ports_in(" ".join(sys.argv[2:]), {"hostfwd": hostport}, __file__)
    runner = ports.substitute(sys.argv[2:], {"hostfwd": hostport})

    # per-process temp file, not a fixed /tmp path: parallel lit runs (also
    # across worktrees) would share and unlink each other's askpass script
    fd, askpass = tempfile.mkstemp(prefix="moosk-ssh-askpass.", suffix=".sh")
    with os.fdopen(fd, "w") as f:
        f.write(ASKPASS)
    os.chmod(askpass, 0o755)

    try:
        return run_qemu(hostport, cmd, runner, askpass)
    finally:
        os.unlink(askpass)


def run_qemu(hostport, cmd, runner, askpass) -> int:
    qemu = subprocess.Popen(runner, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    ssh_out = []
    ssh_rc = [-1]
    ssh_done = threading.Event()

    def run_ssh() -> None:
        env = dict(os.environ)
        env["SSH_ASKPASS"] = askpass
        env["SSH_ASKPASS_REQUIRE"] = "force"
        env["DISPLAY"] = ":0"
        ssh_cmd = [
            "ssh",
            "-p",
            str(hostport),
            "-o", "StrictHostKeyChecking=no",
            "-o", "UserKnownHostsFile=/dev/null",
            "-o", "PubkeyAuthentication=no",
            "-o", "PreferredAuthentications=password,keyboard-interactive",
            "-o", "NumberOfPasswordPrompts=1",
            "-o", "ConnectTimeout=20",
            "-o", "LogLevel=ERROR",
            "moos@127.0.0.1",
            cmd,
        ]
        r = subprocess.run(ssh_cmd, capture_output=True, text=True, env=env)
        ssh_rc[0] = r.returncode
        ssh_out.append(r.stdout)
        if r.stderr:
            ssh_out.append("ssh-stderr: " + r.stderr)
        ssh_done.set()

    ssh_started = False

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

    feeder = threading.Thread(target=feed_guest, daemon=True)
    feeder.start()

    seen = b""
    for raw in qemu.stdout:
        sys.stdout.write(raw.decode(errors="replace"))
        sys.stdout.flush()
        seen += raw
        if not ssh_started and b"sshd: listening" in seen:
            ssh_started = True
            threading.Thread(target=run_ssh, daemon=True).start()
    qemu.wait()
    if ssh_started:
        ssh_done.wait(timeout=30)
    for chunk in ssh_out:
        sys.stdout.write(chunk)
        sys.stdout.flush()
    if ssh_rc[0] != 0:
        print(f"ssh client exited {ssh_rc[0]}", flush=True)
    return qemu.returncode


if __name__ == "__main__":
    sys.exit(main())

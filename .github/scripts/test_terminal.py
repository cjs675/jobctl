"""Exercise the real interactive CLI in an isolated terminal."""

import errno
import fcntl
import json
import os
import pty
import select
import struct
import subprocess
import sys
import tempfile
import termios
import time


def expect(fd, text):
    screen = bytearray()
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        if select.select([fd], [], [], 0.1)[0]:
            screen.extend(os.read(fd, 65536))
            if text in screen:
                return
    raise RuntimeError(f"Waiting for {text!r}, got {screen[-200:]!r}")


def dashboard(binary, env, stop):
    pid, fd = pty.fork()
    if pid == 0:
        fcntl.ioctl(1, termios.TIOCSWINSZ, struct.pack("HHHH", 32, 110, 0, 0))
        os.execvpe(binary, [binary], env)
    try:
        expect(fd, b"Board")
        if stop:
            os.write(fd, b"\x03")
            expect(fd, b"Ctrl+C again")
            os.write(fd, b"\x03")
        else:
            # A paused dashboard must still wake up on changes from other clients.
            subprocess.check_output([binary, "assign", "demo", "worker", "ExternalUpdate"], env=env, timeout=10)
            expect(fd, b"ExternalUpdate")
            os.write(fd, b"m")
            expect(fd, b"Worker models")
            os.write(fd, b"\x1b")
            expect(fd, b"\x1b")
            if json.loads(subprocess.check_output([binary, "runs"], env=env, timeout=10)):
                raise RuntimeError("Opening the model picker launched a turn")
            os.write(fd, b"f")
            expect(fd, b"Recent events")
            subprocess.check_output([binary, "--as", "worker", "start", "1"], env=env, timeout=10)
            expect(fd, b"started")
            os.write(fd, b"f")
            expect(fd, b"Board")
            os.write(fd, b"\x10")
            expect(fd, b"Command palette")
            os.write(fd, b"/help\r")
            expect(fd, b"Keyboard shortcuts")
            # Enter dismisses help. Only the underlying dashboard should receive q.
            os.write(fd, b"\rq")
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            done, code = os.waitpid(pid, os.WNOHANG)
            if done:
                if code:
                    raise RuntimeError(f"Dashboard exited with status {code}")
                return
            # Drain the final frame so a full PTY buffer cannot block terminal restoration.
            if select.select([fd], [], [], 0.05)[0]:
                try:
                    os.read(fd, 65536)
                except OSError as error:
                    if error.errno != errno.EIO:
                        raise
                    time.sleep(0.01)
        raise RuntimeError("Dashboard failed to exit")
    finally:
        os.close(fd)


def main(binary):
    with tempfile.TemporaryDirectory(dir="/tmp") as home:
        env = dict(os.environ, JOBCTL_HOME=home, TERM="xterm-256color", JOBCTL_NO_MOTION="1")

        def daemon(action):
            result = subprocess.check_output([binary, "daemon", action], env=env, timeout=10)
            return json.loads(result)["status"]

        try:
            dashboard(binary, env, stop=False)
            if daemon("status") != "running":
                raise RuntimeError("The daemon did not survive closing the dashboard")
            dashboard(binary, env, stop=True)
            if daemon("status") != "stopped":
                raise RuntimeError("Double Ctrl+C left the daemon running")
        finally:
            daemon("stop")


if __name__ == "__main__":
    main(sys.argv[1])

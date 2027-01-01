"""Exercise the real interactive CLI in an isolated terminal."""

import errno
import fcntl
import json
import os
import pty
from pathlib import Path
import select
import shutil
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


def dashboard(binary, env, action):
    pid, fd = pty.fork()
    if pid == 0:
        fcntl.ioctl(1, termios.TIOCSWINSZ, struct.pack("HHHH", 32, 110, 0, 0))
        os.execvpe(binary, [binary], env)
    try:
        expect(fd, b"Board")
        if action == "install":
            os.write(fd, b"U")
            expect(fd, b"99.0.0")
            os.write(fd, b"i")
            expect(fd, b"Install now?")
            os.write(fd, b"y")
        elif action == "stop":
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
            # ANSI redraws also contain ESC. Wait for the Board footer before sending f.
            expect(fd, b"dispatch")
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
            os.write(fd, b"/update\r")
            expect(fd, b"99.0.0")
            os.write(fd, b"i")
            expect(fd, b"Install now?")
            os.write(fd, b"\x1b")
            expect(fd, b"auto-update")
            os.write(fd, b"a")
            expect(fd, b"automatic")
            os.write(fd, b"y")
            expect(fd, b"Enabled")
            # q closes the update panel without the ambiguity of a standalone ESC.
            os.write(fd, b"q\x10")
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
        root = Path(home)
        keg = root / "Cellar/jobctl/test"
        (keg / "bin").mkdir(parents=True)
        (keg / "INSTALL_RECEIPT.json").write_text('{"source":{"tap":"cjs675/tap"}}')
        binary = shutil.copy(binary, str(keg / "bin/jobctl"))
        tools = root / "bin"
        tools.mkdir()
        curl = tools / "curl"
        curl.write_text("""#!/bin/sh
echo checked >> "$JOBCTL_HOME/checks"
echo '{"tag_name":"v99.0.0","draft":false,"prerelease":false}'
""")
        brew = tools / "brew"
        brew.write_text("""#!/bin/sh
case "$1" in
  update) ;;
  info) echo '{"formulae":[{"full_name":"cjs675/tap/jobctl","versions":{"stable":"99.0.0"},"pinned":false,"linked_keg":"99.0.0"}]}' ;;
  upgrade) test ! -e "$JOBCTL_HOME/jobctl.sock" && touch "$JOBCTL_HOME/installed" ;;
  *) exit 1 ;;
esac
""")
        for tool in [curl, brew]:
            tool.chmod(0o755)
        env = dict(os.environ, JOBCTL_HOME=home, TERM="xterm-256color", JOBCTL_NO_MOTION="1",
                   PATH=f"{tools}:/usr/bin:/bin")

        def daemon(action):
            result = subprocess.check_output([binary, "daemon", action], env=env, timeout=10)
            return json.loads(result)["status"]

        try:
            dashboard(binary, env, "stop")
            assert not (root / "checks").exists()
            dashboard(binary, env, "quit")
            if daemon("status") != "running":
                raise RuntimeError("The daemon did not survive closing the dashboard")
            assert not (root / "installed").exists()
            assert (root / "checks").read_text().splitlines() == ["checked"]
            dashboard(binary, env, "stop")
            if daemon("status") != "stopped":
                raise RuntimeError("Double Ctrl+C left the daemon running")
            assert (root / "installed").exists()
            assert (root / "checks").read_text().splitlines() == ["checked", "checked"]
            (root / "installed").unlink()
            subprocess.check_output([binary, "update", "--auto", "off"], env=env, timeout=10)
            dashboard(binary, env, "install")
            assert daemon("status") == "stopped"
            assert (root / "installed").exists()
            assert (root / "checks").read_text().splitlines() == ["checked"] * 3
        finally:
            daemon("stop")


if __name__ == "__main__":
    main(sys.argv[1])

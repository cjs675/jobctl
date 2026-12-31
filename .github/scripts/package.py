"""Package the native release build and test the extracted binary offline."""

import json
import os
from pathlib import Path
import platform
import subprocess
import tarfile
import tempfile


def smoke_test(binary, version, home):
    env = dict(os.environ, JOBCTL_HOME=str(home))

    def cli(*args):
        return subprocess.check_output([binary, *args], env=env, text=True, timeout=10).strip()

    if cli("--version") != f"jobctl {version}":
        raise RuntimeError("Packaged binary does not match Cargo.toml")
    if json.loads(cli("daemon", "status"))["status"] != "stopped":
        raise RuntimeError("Unexpected daemon before first use")
    try:
        cli("assign", "demo", "worker", "Test the release")
        cli("--as", "worker", "start", "1")
        cli("--as", "worker", "submit", "1", "Archive verified")
        cli("approve", "1", "Reviewed")
        if json.loads(cli("board", "demo"))[0]["state"] != "approved":
            raise RuntimeError("Expected an approved task")
        if not json.loads(cli("recall", "demo", "verified")):
            raise RuntimeError("Could not find the submitted report")
    finally:
        cli("daemon", "stop")
    if json.loads(cli("daemon", "status"))["status"] != "stopped":
        raise RuntimeError("Packaged daemon did not stop")


def main():
    metadata = subprocess.check_output(
        ["cargo", "+stable", "metadata", "--frozen", "--no-deps", "--format-version", "1"]
    )
    version = json.loads(metadata)["packages"][0]["version"]
    system = {"Linux": "linux", "Darwin": "macos"}[platform.system()]
    arch = {"x86_64": "x86_64", "aarch64": "arm64", "arm64": "arm64"}[platform.machine()]
    name = f"jobctl-v{version}-{system}-{arch}"
    archive = Path("target/dist") / f"{name}.tar.gz"
    archive.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(archive, "w:gz") as tar:
        for source in map(Path, ["target/release/jobctl", "LICENSE", "README.md"]):
            tar.add(source, arcname=f"{name}/{source.name}", recursive=False)

    # Short paths keep Unix socket names within the macOS limit.
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        subprocess.run(["tar", "-xzf", archive, "-C", tmp], check=True)
        smoke_test(Path(tmp) / name / "jobctl", version, Path(tmp) / "home")
    print(f"Verified {archive}")


if __name__ == "__main__":
    main()

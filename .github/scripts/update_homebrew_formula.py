#!/usr/bin/env python3
import re
import sys
from pathlib import Path


def replace_once(text: str, pattern: str, replacement: str, label: str) -> str:
    updated, count = re.subn(pattern, replacement, text, count=1, flags=re.MULTILINE)
    if count != 1:
        raise ValueError(f"Expected exactly one {label} in the Homebrew formula")
    return updated


def main() -> None:
    if len(sys.argv) != 5:
        raise SystemExit(
            "usage: update_homebrew_formula.py FORMULA TAG SHA256SUMS SOURCE_SHA256"
        )

    formula_path = Path(sys.argv[1])
    tag = sys.argv[2]
    checksums_path = Path(sys.argv[3])
    source_sha = sys.argv[4]
    tag_match = re.fullmatch(r"v(\d+\.\d+\.\d+)", tag)
    if not tag_match:
        raise ValueError(f"Invalid stable release tag: {tag}")
    version = tag_match.group(1)
    if not re.fullmatch(r"[0-9a-f]{64}", source_sha):
        raise ValueError("Invalid source archive SHA-256")

    checksums = {}
    for line in checksums_path.read_text().splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  (jobctl-[^\s]+)", line)
        if match:
            checksums[match.group(2)] = match.group(1)

    targets = {
        "linux-x86_64": "jobctl-v{}-linux-x86_64.tar.gz".format(version),
        "linux-arm64": "jobctl-v{}-linux-arm64.tar.gz".format(version),
        "macos-arm64": "jobctl-v{}-macos-arm64.tar.gz".format(version),
    }
    missing = [name for name in targets.values() if name not in checksums]
    if missing:
        raise ValueError(f"SHA256SUMS is missing required archives: {', '.join(missing)}")

    formula = formula_path.read_text()
    formula = replace_once(
        formula,
        r'^  version "[^"]+"$',
        f'  version "{version}"',
        "version",
    )

    for target, archive in targets.items():
        pattern = (
            r'(?P<indent>      )url "https://github\.com/cjs675/jobctl/releases/'
            r'download/v[^"]+/jobctl-v[^"]+-'
            + re.escape(target)
            + r'\.tar\.gz"\n(?P=indent)sha256 "[0-9a-f]{64}"'
        )
        replacement = (
            f'      url "https://github.com/cjs675/jobctl/releases/download/'
            f'{tag}/{archive}"\n'
            f'      sha256 "{checksums[archive]}"'
        )
        formula = replace_once(formula, pattern, replacement, f"{target} archive")

    source_url = (
        f"https://github.com/cjs675/jobctl/archive/refs/tags/{tag}.tar.gz"
    )
    intel_block = re.compile(
        r'(?P<start>    on_intel do\n)'
        r'(?P<indent>      )url "[^"]*macos-x86_64\.tar\.gz"\n'
        r'(?P=indent)sha256 "[0-9a-f]{64}"\n'
        r'(?P<end>    end)',
        re.MULTILINE,
    )
    formula, count = intel_block.subn(
        lambda match: (
            match.group("start")
            + f'{match.group("indent")}url "{source_url}"\n'
            + f'{match.group("indent")}sha256 "{source_sha}"\n'
            + f'{match.group("indent")}depends_on "rust" => :build\n'
            + match.group("end")
        ),
        formula,
        count=1,
    )
    if count != 1:
        raise ValueError("Expected exactly one Intel macOS archive block")

    formula = replace_once(
        formula,
        r'  def install\n    bin\.install "jobctl"\n  end',
        (
            '  def install\n'
            '    if OS.mac? && Hardware::CPU.intel?\n'
            '      system "cargo", "install", "--locked", "--root", prefix, "--path", "."\n'
            '    else\n'
            '      bin.install "jobctl"\n'
            '    end\n'
            '  end'
        ),
        "install method",
    )

    formula_path.write_text(formula)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as exc:
        raise SystemExit(str(exc)) from exc

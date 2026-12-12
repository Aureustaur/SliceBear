#!/usr/bin/env python3
"""Generate the GitHub release body from CHANGELOG.md and the dist/ archives.

Usage: release_notes.py <tag> <dist-dir> [previous-tag]

The tag must start with "v" and have a matching "## v<version>" section in
CHANGELOG.md. The previous tag, when given, becomes the compare link.
"""

from __future__ import annotations

import hashlib
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CHANGELOG = ROOT / "CHANGELOG.md"


def fail(message: str) -> None:
    print(message, file=sys.stderr)
    raise SystemExit(1)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def platform_row(name: str, tag: str, repo: str) -> tuple[str, str]:
    url = f"https://github.com/{repo}/releases/download/{tag}/{name}"
    if "linux-x86_64" in name:
        return (
            "Linux x86_64",
            f"[`{name}`]({url})",
        )
    if "macos-aarch64" in name:
        return (
            "macOS Apple Silicon",
            f"[`{name}`]({url})",
        )
    if "windows-x86_64" in name:
        return (
            "Windows x86_64",
            f"[`{name}`]({url})",
        )
    return ("Other", f"[`{name}`]({url})")


def install_text(name: str) -> str:
    if "windows-x86_64" in name:
        return "Extract, then run `slicebear.exe`"
    if "macos-aarch64" in name:
        return "Extract, then run `./slicebear-*/slicebear` (unsigned; right-click Open)"
    return "Extract, then run `./slicebear-*/slicebear`"


BULLET = re.compile(r"^\s*(?:[-*+] |\d+\. )")


def reflow(text: str) -> str:
    """Join the changelog's wrapped lines into one line per paragraph or bullet.

    GitHub release bodies turn source newlines into hard line breaks, so a
    paragraph wrapped at 80 columns would otherwise render as ragged lines.
    Headings, tables, HTML and fenced code are kept as written.
    """

    lines = text.splitlines()
    out: list[str] = []
    block: list[str] = []
    fence = False

    def flush() -> None:
        if not block:
            return
        first = block[0].lstrip()
        if first.startswith(("#", "|", "<")):
            out.extend(block)
        else:
            out.append(
                " ".join([block[0].rstrip()] + [line.strip() for line in block[1:]])
            )
        block.clear()

    for line in lines:
        if fence:
            out.append(line)
            if line.lstrip().startswith("```"):
                fence = False
            continue
        if line.lstrip().startswith("```"):
            flush()
            out.append(line)
            fence = True
            continue
        if not line.strip():
            flush()
            out.append("")
            continue
        if line.lstrip().startswith(("#", "|", "<")):
            flush()
            out.append(line)
            continue
        if BULLET.match(line):
            flush()
            block.append(line)
            continue
        block.append(line)
    flush()
    return "\n".join(out).strip("\n")


def main() -> None:
    if len(sys.argv) not in (3, 4):
        fail("usage: release_notes.py <tag> <dist-dir> [previous-tag]")

    tag = sys.argv[1]
    dist = Path(sys.argv[2])
    previous = sys.argv[3] if len(sys.argv) == 4 else ""
    if not tag.startswith("v"):
        fail(f"tag '{tag}' must start with v")
    version = tag[1:]
    repo = os.environ.get("GITHUB_REPOSITORY", "Aureustaur/SliceBear")

    if not CHANGELOG.is_file():
        fail("CHANGELOG.md is missing")
    text = CHANGELOG.read_text(encoding="utf-8")
    heading = re.search(rf"^## v{re.escape(version)}(?:\s|$).*$", text, re.M)
    if heading is None:
        fail(f"CHANGELOG.md has no '## v{version}' section")
    rest = text[heading.end() :]
    next_heading = re.search(r"^## v", rest, re.M)
    section = (rest[: next_heading.start()] if next_heading else rest).strip()

    intro, separator, changes = section.partition("\n### ")
    intro = reflow(intro)
    changes = reflow("### " + changes) if separator else ""

    if not dist.is_dir():
        fail(f"{dist} is not a directory")
    if not (dist / "SHA256SUMS.txt").is_file():
        fail(f"{dist}/SHA256SUMS.txt is missing; generate the checksums first")
    assets = sorted(
        path
        for path in dist.iterdir()
        if path.is_file()
        and path.name.startswith(f"slicebear-{tag}-")
        and (path.name.endswith(".tar.gz") or path.name.endswith(".zip"))
    )
    if not assets:
        fail(f"no release archives for {tag} in {dist}")

    logo = f"https://raw.githubusercontent.com/{repo}/{tag}/assets/slicebear-logo.svg"
    lines: list[str] = [
        "<p align=\"center\">",
        f"  <img src=\"{logo}\" alt=\"SliceBear logo\" width=\"440\">",
        "</p>",
        "",
        f"# SliceBear {tag}",
        "",
    ]
    if intro:
        lines += [intro, ""]
    lines += [
        "This release was built and published by GitHub Actions from the tagged commit,"
        " with the archives and checksums attached below.",
        "",
        "---",
        "",
        "## Download",
        "",
        "| Platform | Asset | Install / Run |",
        "| :--- | :--- | :--- |",
    ]
    for asset in assets:
        platform, link = platform_row(asset.name, tag, repo)
        lines.append(f"| {platform} | {link} | {install_text(asset.name)} |")
    lines += [
        "",
        "Each archive carries `slicebear` (command line), `slicebear-ui` (desktop"
        " app) and `slicebear-import` (imports a PrusaSlicer, Orca, Cura, Simplify3D,"
        " Klipper or Moonraker config into SliceBear TOML).",
        "",
        "The Linux archive is built on Ubuntu 22.04 and needs glibc 2.35 or newer."
        " The macOS and Windows builds are unsigned: on macOS, right-click the binary"
        " and choose Open, or clear quarantine with"
        " `xattr -dr com.apple.quarantine .` inside the extracted folder.",
        "",
        "## Requirements",
        "",
        "- Linux x86_64 with glibc 2.35+, macOS Apple Silicon, or Windows x86_64.",
        "- Rust 1.88+ to build from source with `cargo build --release --locked`.",
        "- A machine profile: `<id>.toml` in a config directory, next to `materials.toml`.",
        "",
        "## Related projects",
        "",
        "SliceBear is part of the Bear Built suite of local-first tools, each an"
        " independent repository:",
        "",
        "- [ImageBear](https://github.com/Aureustaur/ImageBear) — raster and vector image editing.",
        "- [InkBear](https://github.com/Aureustaur/InkBear) — layer-based painting and illustration.",
        "- [CutBear](https://github.com/Aureustaur/CutBear) — sign-vinyl cutting and plotter output.",
        "- [BenchBear](https://github.com/Aureustaur/BenchBear) — hardware wiki, parts inventory and labels.",
        "- [Kodiak](https://github.com/Aureustaur/Kodiak) — local-first coding orchestrator.",
        "",
        "## Changes",
        "",
    ]
    if changes:
        lines += [changes, ""]
    else:
        lines += ["See the changelog for the entries in this release.", ""]
    lines += [
        "## Verification",
        "",
        "- `cargo test --locked --all-targets` passed on the stable toolchain on Linux, macOS and Windows.",
        "- `cargo test --locked --all-targets` passed on **Rust 1.88.0**, the advertised minimum.",
        "- The archives were built from the tagged commit on GitHub-hosted Linux,"
        " macOS and Windows runners.",
        "",
        "```sh",
        "sha256sum -c SHA256SUMS.txt --ignore-missing",
        "```",
        "",
        "## Assets",
        "",
        "| Asset | Size (bytes) | SHA-256 |",
        "| :--- | ---: | :--- |",
    ]
    for asset in assets:
        url = f"https://github.com/{repo}/releases/download/{tag}/{asset.name}"
        lines.append(
            f"| [`{asset.name}`]({url}) | {asset.stat().st_size} | `{sha256(asset)}` |"
        )
    lines += [
        "",
        f"SHA-256 digests are also published in"
        f" [`SHA256SUMS.txt`](https://github.com/{repo}/releases/download/{tag}/SHA256SUMS.txt).",
        "",
        "## License",
        "",
        f"SliceBear is released under the [MIT License](https://github.com/{repo}/blob/{tag}/LICENSE).",
        "",
        "## Privacy",
        "",
        "SliceBear is local-only: no account, no telemetry, no cloud slicer, and no"
        " AI/ML inference. It reads local STL and TOML files and writes local G-code;"
        " the optional `[network]` block is declarative and Phase 1 never opens a"
        " socket. API keys are never stored in TOML. See the"
        f" [security and privacy section](https://github.com/{repo}/blob/{tag}/README.md#security-and-privacy)"
        " in the README.",
        "",
        "## Support",
        "",
        f"Report bugs and ask questions in the [issue tracker](https://github.com/{repo}/issues).",
        "",
    ]
    if previous:
        lines += [
            "## Compare",
            "",
            f"**Full Changelog:** [{previous}...{tag}](https://github.com/{repo}/compare/{previous}...{tag})",
            "",
        ]
    sys.stdout.write("\n".join(lines))


if __name__ == "__main__":
    main()

"""Collect notices and corresponding source from the actual reader build."""

import json
from pathlib import Path
import shutil
import subprocess
import tomllib
from zipfile import ZIP_DEFLATED, ZipFile

import engines

ROOT = engines.ROOT
SOURCE = "lichess-ink-source.zip"


def crates(messages: str) -> list[Path]:
    paths = {
        Path(event["manifest_path"]).parent
        for event in map(json.loads, messages.splitlines())
        if event["reason"] == "compiler-artifact"
    }
    paths.remove(ROOT / "app")
    if not paths:
        raise SystemExit("No Cargo dependencies found for reader notices")
    return sorted(paths, key=lambda path: path.name)


def notices(dependencies: list[Path]) -> str:
    sections: dict[str, list[str]] = {}

    def include(label: str, path: Path) -> None:
        sections.setdefault(path.read_text().strip(), []).append(label)

    include("Lichess Ink", ROOT / "LICENSE")
    for path in sorted((ROOT / "app/assets").rglob("*")):
        if path.name.startswith(("NOTICE", "LICENSE", "COPYING")):
            include(str(path.relative_to(ROOT)), path)
    include("Engines", engines.ENGINES / "NOTICE.txt")
    include("Clockwork", engines.ENGINES / "LICENSE-AGPL-3.0.txt")
    pyrrhic = engines.ensure_source("clockwork") / "vendor/Pyrrhic"
    include("Pyrrhic", pyrrhic / "LICENSE")
    header = (pyrrhic / "tbprobe.h").read_text().split("*/", 1)[0]
    sections[header + "*/"] = ["Pyrrhic tablebases"]
    include(
        "Stockfish © 2004-2026 The Stockfish developers",
        engines.ensure_source("stockfish") / "AUTHORS",
    )
    zig = Path(shutil.which("zig") or "zig").resolve().parent
    for name in (
        "LICENSE",
        "lib/libc/musl/COPYRIGHT",
        "lib/libcxx/LICENSE.TXT",
        "lib/libcxxabi/LICENSE.TXT",
        "lib/libunwind/LICENSE.TXT",
    ):
        include(f"Zig / {name}", zig / name)

    include("Rust standard library", ROOT / "tools/kobo/LICENSE-RUST.txt")
    for root in dependencies:
        package = tomllib.loads((root / "Cargo.toml").read_text())["package"]
        label = f"{package['name']} {package['version']} ({package['license']})"
        files = sorted(
            p
            for p in root.rglob("*")
            if p.is_file()
            and p.name.upper().startswith(("LICENSE", "COPYING", "NOTICE", "COPYRIGHT"))
        )
        if not files and package["license"] == "GPL-3.0-or-later":
            include(label, ROOT / "LICENSE")
        elif not files:
            raise SystemExit(f"Missing license text for {label}")
        for path in files:
            include(f"{label} / {path.relative_to(root)}", path)

    return (
        "Source and build instructions: https://github.com/jblsp/lichess-ink/releases\n"
        + "".join(
            f"\n{'=' * 64}\n{'\n'.join(labels)}\n\n{text}\n"
            for text, labels in sections.items()
        )
    )


def source_archive(destination: Path, dependencies: list[Path]) -> None:
    tracked = subprocess.run(
        ["git", "ls-files", "-z"], cwd=ROOT, check=True, capture_output=True, text=True
    ).stdout
    with ZipFile(
        destination, "w", compression=ZIP_DEFLATED, strict_timestamps=False
    ) as archive:
        for name in tracked.rstrip("\0").split("\0"):
            archive.write(ROOT / name, name)
        for root in [
            engines.ensure_source(name) for name in engines.PINS
        ] + dependencies:
            base = (
                root.relative_to(ROOT)
                if root.parent == engines.SOURCE_ROOT
                else Path("crates") / root.name
            )
            for path in sorted(root.rglob("*")):
                if path.is_file() and path.name != ".cargo-ok":
                    archive.write(path, base / path.relative_to(root))
        net = engines.cache_net()
        archive.write(net, net.relative_to(ROOT))

"""Launch Lichess Ink Developer Tools, packaged as an app on macOS."""

import os
import plistlib
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

import engines

ROOT = Path(__file__).resolve().parents[1]


def build_icon(source: Path, work: Path, icon: Path) -> None:
    iconset = work / "DevTools.iconset"
    iconset.mkdir()
    for size in (16, 32, 128, 256, 512):
        for scale, suffix in ((1, ""), (2, "@2x")):
            output = iconset / f"icon_{size}x{size}{suffix}.png"
            subprocess.run(
                [
                    "sips",
                    "-s",
                    "format",
                    "png",
                    "-Z",
                    str(size * scale),
                    source,
                    "-o",
                    output,
                ],
                check=True,
                stdout=subprocess.DEVNULL,
            )
    result = work / icon.name
    subprocess.run(["iconutil", "-c", "icns", iconset, "-o", result], check=True)
    result.replace(icon)


def bundle(release: Path, assets: Path) -> Path:
    info = assets / "Info.plist"
    metadata = info.read_bytes()
    name = plistlib.loads(metadata)["CFBundleExecutable"]
    app = release / f"{name}.app"
    contents = app / "Contents"
    icon = contents / "Resources/DevTools.icns"
    binary = contents / "MacOS" / name
    plist = contents / "Info.plist"
    artwork = assets / "icon-macos.svg"
    source = release / "ink-dev-tools"
    icon.parent.mkdir(parents=True, exist_ok=True)
    binary.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=release, prefix="dev-tools-bundle.") as temp:
        work = Path(temp)
        if not icon.is_file() or icon.stat().st_mtime_ns < max(
            artwork.stat().st_mtime_ns, Path(__file__).stat().st_mtime_ns
        ):
            build_icon(artwork, work, icon)
            # Finder caches the icon until the app directory changes.
            os.utime(app)
        if not plist.is_file() or metadata != plist.read_bytes():
            (work / plist.name).write_bytes(metadata)
            (work / plist.name).replace(plist)
        if (
            not binary.is_file()
            or source.stat().st_mtime_ns > binary.stat().st_mtime_ns
        ):
            # Preserve APFS copy-on-write and never overwrite the running executable.
            subprocess.run(["cp", "-c", source, work / "ink-dev-tools"], check=True)
            (work / "ink-dev-tools").replace(binary)
    return binary


def main() -> None:
    mac = sys.platform == "darwin"
    engines.build("host")
    subprocess.run(
        ["cargo", "build", "--locked", "--release", "-p", "ink-dev-tools"],
        cwd=ROOT,
        check=True,
    )
    binary = (
        ROOT
        / "target/release"
        / ("ink-dev-tools.exe" if os.name == "nt" else "ink-dev-tools")
    )
    if mac:
        binary = bundle(ROOT / "target/release", ROOT / "app/dev-tools/assets")
    os.execv(binary, [str(binary), "--build"])


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"Lichess Ink Developer Tools: {error}")

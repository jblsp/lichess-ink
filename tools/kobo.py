"""Build and deploy the standalone reader app from the host."""

import argparse
import os
import shutil
import struct
import subprocess
import sys
import tomllib
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZipFile

import engines
import licenses

ROOT = Path(__file__).resolve().parents[1]
TARGET = engines.ARM_TARGET
PROFILE = "reader"
STAGE = ROOT / "target/kobo"
APP = Path(".adds/lichess-ink/kobo")
LAUNCHER = APP.with_name("launch.sh")
ENGINE_NAMES = tuple(engines.BINARIES.values())
ENGINES = APP.parent / "engines"
MENU = Path(".adds/nm/lichess-ink")
BINARIES = (APP, *(ENGINES / name for name in ENGINE_NAMES))
NOTICES = APP.parent / "licenses/NOTICES.txt"
FILES = (*BINARIES, LAUNCHER, NOTICES, MENU)
ARCHIVE = f"lichess-ink-generic-linux-{TARGET.split('-')[0]}.zip"
# Separate Cargo outputs too: both profiles produce a binary named kobo.
BUILDS = {
    "libra2": (ROOT / "target/libra2-build", STAGE),
    "generic-linux": (
        ROOT / "target/generic-linux-build",
        ROOT / "target/generic-linux",
    ),
}


def arm_env() -> dict[str, str]:
    env = os.environ.copy()
    defaults = {
        "CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER": "rust-lld",
        f"CC_{TARGET}": "zig cc -target arm-linux-musleabihf",
        f"CFLAGS_{TARGET}": "-O3 -ffunction-sections -fdata-sections -fPIC",
        f"AR_{TARGET}": "zig ar",
    }
    for key, value in defaults.items():
        if not env.get(key):
            env[key] = value
    # Zig supplies its own target. Don't let cc-rs pass a second one.
    env["CRATE_CC_NO_DEFAULTS"] = "1"
    return env


def check_targets() -> None:
    # Keep development and preview features out of both host and ARM checks.
    for device, (target_dir, _) in BUILDS.items():
        options = [
            "--locked",
            "--no-default-features",
            "--features",
            device,
            "--bin",
            "kobo",
            "--target-dir",
            target_dir,
        ]
        subprocess.run(
            ["cargo", "check", *options, "--target", TARGET],
            cwd=ROOT,
            env=arm_env(),
            check=True,
        )
        subprocess.run(
            ["cargo", "test", "--lib", "--test", "reader_diagnostics", *options],
            cwd=ROOT,
            check=True,
        )


def build(device: str, *, release: bool = False, with_source: bool = False) -> None:
    target_dir, destination = BUILDS[device]
    features = device if release else f"{device},development"
    if release:
        destination = destination.parent / "reader-release" / device
        destination.parent.mkdir(exist_ok=True)
    engine_output = engines.build("kobo")
    cargo = subprocess.run(
        [
            "cargo",
            "build",
            "--message-format=json-render-diagnostics",
            "--locked",
            "--profile",
            PROFILE,
            "--no-default-features",
            "--features",
            features,
            "--bin",
            "kobo",
            "--target",
            TARGET,
            "--target-dir",
            target_dir,
        ],
        cwd=ROOT,
        env=arm_env(),
        check=True,
        stdout=subprocess.PIPE,
        text=True,
    )
    dependencies = licenses.crates(cargo.stdout)
    libdir, sysroot = subprocess.run(
        ["rustc", "--print", "target-libdir", "--print", "sysroot"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.splitlines()
    objcopy = Path(libdir).parent / "bin/rust-objcopy"
    env = os.environ.copy()
    if sys.platform.startswith("linux"):
        # Invoking rust-objcopy directly bypasses rustup's libLLVM search path.
        previous = env.get("LD_LIBRARY_PATH")
        env["LD_LIBRARY_PATH"] = str(Path(sysroot) / "lib") + (
            os.pathsep + previous if previous else ""
        )
    with TemporaryDirectory(dir=destination.parent) as work:
        stage = Path(work) / "kobo"
        (stage / APP.parent).mkdir(parents=True)
        (stage / MENU.parent).mkdir(parents=True)
        (stage / ENGINES).mkdir(parents=True)
        # Keep symbols in the host artifacts for diagnostics.
        for path in BINARIES:
            source = (
                target_dir / TARGET / PROFILE / APP.name
                if path == APP
                else engine_output / path.name
            )
            subprocess.run(
                [objcopy, "--strip-all", source, stage / path], env=env, check=True
            )
        shutil.copy(ROOT / "tools/kobo/launch.sh", stage / LAUNCHER)
        shutil.copy(ROOT / "tools/kobo/nickelmenu.conf", stage / MENU)
        (stage / NOTICES.parent).mkdir()
        (stage / NOTICES).write_text(licenses.notices(dependencies))
        if with_source:
            archive = Path(work) / licenses.SOURCE
            licenses.source_archive(archive, dependencies)
            archive.replace(destination.parent / archive.name)
        size = sum((stage / path).stat().st_size for path in FILES)
        if device == "generic-linux":
            archive = Path(work) / ARCHIVE
            with ZipFile(archive, "w", compression=ZIP_DEFLATED) as package:
                for path in FILES:
                    package.write(stage / path, path)
            archive.replace(destination.parent / archive.name)
        if destination.exists():
            shutil.rmtree(destination)
        stage.replace(destination)
    if release:
        verify_stage(device, destination)
    print(f"Staged {device} in {destination} ({size:,} bytes)")


def static_arm_binary(path: Path) -> bool:
    # Check the ELF32 ABI and loadable entry point without executing a reader
    # binary or requiring an ARM-specific readelf on the host.
    size = path.stat().st_size
    if size < 52 or not os.access(path, os.X_OK):
        return False
    with path.open("rb") as binary:
        header = binary.read(52)
        kind, machine, _, entry, table, _, abi, _, stride, count = struct.unpack_from(
            "<HHIIIIIHHH",
            header,
            16,
        )
        if (
            header[:7] != b"\x7fELF\x01\x01\x01"
            or kind != 2
            or machine != 40  # ET_EXEC, EM_ARM
            or abi & 0xFF000600 != 0x05000400  # EABI5, hard-float
            or stride != 32
            or table + count * stride > size
        ):
            return False
        binary.seek(table)
        executable = False
        for _ in range(count):
            kind, offset, address, _, length, _, flags, _ = struct.unpack(
                "<8I", binary.read(stride)
            )
            if kind in (2, 3) or offset + length > size:  # PT_DYNAMIC or PT_INTERP
                return False
            if (
                kind == 1 and flags & 1 and address <= entry < address + length
            ):  # PT_LOAD, PF_X
                executable = True
        return executable


def verify_stage(device: str, stage: Path | None = None) -> None:
    if stage is None:
        _, stage = BUILDS[device]
    files = {
        path.relative_to(stage)
        for path in stage.rglob("*")
        if path.is_symlink() or not path.is_dir()
    }
    if files != set(FILES):
        raise SystemExit(
            f"{device}: missing or unexpected staged files: {files ^ set(FILES)}"
        )
    print(f"Checking {device} package")
    for path in FILES:
        item = stage / path
        if item.is_symlink() or not item.is_file() or item.stat().st_size == 0:
            raise SystemExit(f"{device}: invalid staged file {path}")
        if path in BINARIES:
            if not static_arm_binary(item):
                raise SystemExit(
                    f"{device}: expected a static ARM hard-float executable at {path}"
                )
        elif path == NOTICES:
            text = item.read_text()
            if not all(
                name in text
                for name in ("Lichess Ink", "Clockwork", "Stockfish", "shakmaty")
            ):
                raise SystemExit(f"{device}: incomplete notices")
        else:
            source = "launch.sh" if path == LAUNCHER else "nickelmenu.conf"
            if item.read_bytes() != (ROOT / "tools/kobo" / source).read_bytes():
                raise SystemExit(f"{device}: staged {path} differs from {source}")
        print(f"  {path}: {item.stat().st_size:,} bytes")
    if device == "generic-linux":
        archive = stage.parent / ARCHIVE
        with ZipFile(archive) as package:
            if sorted(package.namelist()) != sorted(path.as_posix() for path in FILES):
                raise SystemExit(f"{device}: unexpected archive entries")
            for path in FILES:
                if package.read(path.as_posix()) != (stage / path).read_bytes():
                    raise SystemExit(f"{device}: archive differs from staged {path}")
        print(f"  {ARCHIVE}: {archive.stat().st_size:,} bytes compressed")


def find_mount(root: Path) -> Path:
    patterns = ("Volumes/*", "media/*", "media/*/*", "run/media/*", "run/media/*/*")
    mounts = {
        marker.parent.resolve()
        for pattern in patterns
        for marker in root.glob(f"{pattern}/.kobo")
        if marker.is_dir() and not marker.is_symlink()
    }
    if not mounts:
        raise SystemExit("Connect the Kobo over USB or set KOBO_MOUNT.")
    if len(mounts) > 1:
        paths = ", ".join(map(str, sorted(mounts)))
        raise SystemExit(f"Multiple Kobo mounts: {paths}. Select one with KOBO_MOUNT.")
    return mounts.pop()


def install(stage: Path, mount: Path) -> None:
    marker = mount / ".kobo"
    if not marker.is_dir() or marker.is_symlink():
        raise SystemExit(f"Not a Kobo mount: {mount}. Check KOBO_MOUNT.")
    for path in FILES:
        if not (stage / path).is_file():
            raise SystemExit(f"Missing staged {path}. Run mise run build-kobo first.")
        dest = mount / path
        for directory in (dest.parent.parent, dest.parent):
            if directory.is_symlink():
                raise SystemExit(f"Refusing to deploy through symlink: {directory}")
        if dest.is_dir():
            raise SystemExit(f"Expected a file, found a directory: {dest}")

    # Publish the menu last so it never points to a missing launcher.
    # Each rename is atomic on the reader's volume, not the set.
    with TemporaryDirectory(dir=mount, prefix=".lichess-ink-") as work:
        for path in FILES:
            (mount / path.parent).mkdir(parents=True, exist_ok=True)
            shutil.copy(stage / path, Path(work) / path.name)
        for path in FILES:
            (Path(work) / path.name).replace(mount / path)


def eject(mount: Path) -> None:
    try:
        subprocess.run(["diskutil", "eject", mount], check=True)
    except (OSError, subprocess.CalledProcessError) as error:
        raise SystemExit(
            f"Deployed to {mount}, but ejection failed: {error}. "
            "Eject manually before disconnecting."
        ) from error


def check_release_version(version: str, tag: str | None) -> None:
    if not version.startswith("0."):
        raise SystemExit(f"ZeroVer requires major version 0, got {version}")
    if tag is not None and tag.removeprefix("v") != version:
        raise SystemExit(f"Release tag {tag} does not match reader version {version}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("build").add_argument("device", choices=BUILDS)
    commands.add_parser("check")
    commands.add_parser("verify")
    commands.add_parser("release").add_argument("--binary-only", action="store_true")
    deploy = commands.add_parser("deploy")
    deploy.add_argument(
        "mount", nargs="?", type=Path, default=os.getenv("KOBO_MOUNT") or None
    )
    args = parser.parse_args()
    if args.command == "check":
        check_targets()
        return
    if args.command == "release":
        version = tomllib.loads((ROOT / "app/Cargo.toml").read_text())["package"][
            "version"
        ]
        tag = (
            os.environ["GITHUB_REF_NAME"]
            if os.getenv("GITHUB_REF_TYPE") == "tag"
            else None
        )
        check_release_version(version, tag)
        build("generic-linux", release=True, with_source=not args.binary_only)
        return
    if args.command == "verify":
        for device in BUILDS:
            build(device)
        for device in BUILDS:
            verify_stage(device)
        return
    if args.command == "build":
        build(args.device)
        return
    mount = args.mount.resolve() if args.mount else find_mount(Path("/"))
    install(STAGE, mount)
    if hasattr(os, "sync"):
        os.sync()
    if sys.platform == "darwin" and mount.is_relative_to("/Volumes"):
        eject(mount)
    print(f"Deployed to {mount}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"Kobo: {error}")

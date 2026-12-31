"""Build the pinned local chess engines for the dev tools and Kobo."""

from __future__ import annotations

import hashlib
import os
import platform
import shlex
import shutil
import subprocess
import sys
import urllib.request
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import BinaryIO

ROOT = Path(__file__).resolve().parents[1]
ENGINES = ROOT / "app/engines"
PATCHES = ENGINES / "patches"
SOURCE_ROOT = ROOT / "target/engines/sources"
CACHE = ROOT / "target/engines/cache"
OUTPUT_ROOT = ROOT / "target/engines"
ARM_TARGET = "armv7-unknown-linux-musleabihf"

PINS = {
    "clockwork": (
        "https://github.com/official-clockwork/Clockwork.git",
        "a18f9585c7765c9b56716099de096a7978d2d1f8",
    ),
    "lps": (
        "https://github.com/87flowers/lps.git",
        "392ee574034b89739928de528e41ed4cab9482e8",
    ),
    "stockfish": (
        "https://github.com/official-stockfish/Stockfish.git",
        "edb0d9db6731067ec50ce619ff372b463bc4dd5d",
    ),
}

STOCKFISH_NET = (
    "nn-61e7af4bb97d.nnue",
    "61e7af4bb97d51eeeb25d322916f86513b5cd3a827ce189c98c6e31946f99e5b",
)

BINARIES = {
    "clockwork": "clockwork",
    "stockfish": "stockfish-19-smallnet",
}


def run(
    command: list[str], cwd: Path | None = None, env: dict[str, str] | None = None
) -> None:
    subprocess.run(command, cwd=cwd, env=env, check=True)


def file_hash(*paths: Path) -> str:
    digest = hashlib.sha256()
    for path in paths:
        digest.update(path.read_bytes())
    return digest.hexdigest()


def ensure_source(name: str) -> Path:
    url, commit = PINS[name]
    dest = SOURCE_ROOT / name
    marker = dest / ".commit"
    if marker.is_file() and marker.read_text().strip() == commit and dest.is_dir():
        return dest

    SOURCE_ROOT.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=SOURCE_ROOT) as scratch:
        work = Path(scratch) / name
        work.mkdir()
        checkout(work, name, url, commit)
        if dest.exists():
            shutil.rmtree(dest)
        work.replace(dest)
    return dest


def checkout(work: Path, name: str, url: str, commit: str) -> None:
    run(["git", "init", "--quiet"], cwd=work)
    run(["git", "remote", "add", "origin", url], cwd=work)
    run(["git", "fetch", "--quiet", "--depth", "1", "origin", commit], cwd=work)
    run(["git", "checkout", "--quiet", "--detach", "FETCH_HEAD"], cwd=work)
    actual = subprocess.run(
        ["git", "rev-parse", "HEAD"],
        cwd=work,
        check=True,
        capture_output=True,
        text=True,
    ).stdout.strip()
    if actual != commit:
        raise SystemExit(f"{name}: expected {commit}, got {actual}")
    shutil.rmtree(work / ".git")
    (work / ".commit").write_text(commit + "\n")


def apply_patch(source: Path, patch_name: str) -> None:
    patch = PATCHES / patch_name
    run(
        [
            "patch",
            "-p1",
            "--batch",
            "--forward",
            "--no-backup-if-mismatch",
            "-i",
            str(patch),
        ],
        cwd=source,
    )


def copy_source(source: Path, target: Path) -> Path:
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(source, target, ignore=shutil.ignore_patterns(".git", ".commit"))
    return target


def cache_net() -> Path:
    CACHE.mkdir(parents=True, exist_ok=True)
    name, expected = STOCKFISH_NET
    dest = CACHE / name
    if dest.is_file() and file_hash(dest) == expected:
        return dest
    request = urllib.request.Request(
        f"https://tests.stockfishchess.org/api/nn/{name}",
        headers={"User-Agent": "Lichess Ink build (https://lichess-ink.jblsp.com)"},
    )
    with TemporaryDirectory(dir=CACHE) as scratch:
        download = Path(scratch) / name
        with (
            urllib.request.urlopen(request, timeout=120) as response,
            download.open("wb") as output,
        ):
            shutil.copyfileobj(response, output)
        actual = file_hash(download)
        if actual != expected:
            raise SystemExit(f"{name}: expected sha256 {expected}, got {actual}")
        download.replace(dest)
    return dest


def compiler_for(target: str) -> list[str]:
    if target == "kobo":
        return ["zig", "c++", "-target", "arm-linux-musleabihf"]
    default = "clang++" if sys.platform == "darwin" else "c++"
    return shlex.split(os.environ.get("CXX", default))


def host_arch(system: str, machine: str) -> str:
    machine = machine.lower()
    if machine in ("arm64", "aarch64"):
        if system == "darwin":
            return "apple-silicon"
        if system.startswith("linux"):
            return "armv8"
    if machine in ("x86_64", "amd64"):
        return "x86-64-modern"
    return "general-64"


def clockwork_sources(source: Path) -> list[str]:
    cmake = (source / "CMakeLists.txt").read_text()
    block = cmake.split("set(srcs", 1)[1].split(")", 1)[0]
    sources = [
        line.strip() for line in block.splitlines() if line.strip().endswith(".cpp")
    ]
    sources.extend(["src/main.cpp", "vendor/Pyrrhic/tbprobe.cpp"])
    return sources


def build_clockwork(target: str, build: Path, output: Path) -> None:
    source = copy_source(ensure_source("clockwork"), build)
    apply_patch(source, "clockwork-armv7.patch")
    lps = ensure_source("lps")
    commit = PINS["clockwork"][1]
    generated = source / "gen/util"
    generated.mkdir(parents=True, exist_ok=True)
    (generated / "version.cpp").write_text(
        '#include "util/version.hpp"\n'
        "#include <string_view>\n"
        "namespace Clockwork {\n"
        f'const std::string_view GIT_VERSION{{"{commit[:8]}"}};\n'
        f'const std::string_view GIT_HASH{{"{commit}"}};\n'
        "}\n"
    )
    compiler = compiler_for(target)
    includes = [
        "-Isrc",
        f"-I{lps / 'include'}",
        "-Ivendor/Pyrrhic",
    ]
    objects: list[Path] = []
    objs = build / ".obj"
    objs.mkdir(exist_ok=True)
    files = [*clockwork_sources(source), "gen/util/version.cpp"]
    for name in files:
        rel = name.removeprefix("gen/util/")
        object_path = objs / (rel.replace("/", "_") + ".o")
        objects.append(object_path)
        run(
            [
                *compiler,
                "-std=c++20",
                "-O3",
                "-DNDEBUG",
                *includes,
                "-c",
                name,
                "-o",
                str(object_path),
            ],
            cwd=source,
        )
    link = [*compiler, "-std=c++20", "-O3"]
    if target == "kobo":
        link.extend(["-static", "-s"])
    link.extend(["-o", str(output), *map(str, objects)])
    link.append("-lpthread")
    if target == "kobo" or sys.platform.startswith("linux"):
        link.append("-latomic")
    run(link, cwd=source)


def build_stockfish(target: str, build: Path, output: Path) -> None:
    source = copy_source(ensure_source("stockfish"), build)
    apply_patch(source, "stockfish-19-smallnet.patch")
    net = cache_net()
    shutil.copy2(net, source / "src" / STOCKFISH_NET[0])
    make = ["make", "build", "numa=no", f"CXX={shlex.join(compiler_for(target))}"]
    if target == "kobo":
        make.extend(
            [
                "ARCH=armv7-neon",
                "COMP=clang",
                "KERNEL=Linux",
            ]
        )
    else:
        arch = host_arch(sys.platform, platform.machine())
        make.append(f"ARCH={arch}")
        if arch == "apple-silicon":
            # Stockfish's Darwin default (10.15) predates arm64 macOS.
            make.append("mac_target_flags=-mmacosx-version-min=11.0 -arch arm64")
    run(make, cwd=source / "src")
    shutil.copy2(source / "src/stockfish", output)


BUILDERS = {
    "clockwork": build_clockwork,
    "stockfish": build_stockfish,
}


def tool_identity(command: list[str]) -> tuple[str | None, list[str], str]:
    version = subprocess.run(command, check=True, capture_output=True, text=True)
    return shutil.which(command[0]), command, version.stdout + version.stderr


def cache_key(target: str) -> str:
    # The script covers all fixed compiler/linker flags and generated sources.
    # Include external flags read by Make, the compiler and the SDK as well.
    flags = (
        "CPPFLAGS",
        "CFLAGS",
        "CXXFLAGS",
        "LDFLAGS",
        "EXTRACXXFLAGS",
        "EXTRALDFLAGS",
        "MAKEFLAGS",
        "SDKROOT",
        "MACOSX_DEPLOYMENT_TARGET",
        "CPATH",
        "CPLUS_INCLUDE_PATH",
        "LIBRARY_PATH",
        "SOURCE_DATE_EPOCH",
    )
    inputs = (
        target,
        sys.platform,
        platform.machine(),
        PINS,
        STOCKFISH_NET,
        file_hash(
            Path(__file__),
            PATCHES / "clockwork-armv7.patch",
            PATCHES / "stockfish-19-smallnet.patch",
        ),
        tool_identity([*compiler_for(target), "--version"]),
        tool_identity(["make", "--version"]),
        tool_identity(["zig", "version"]) if target == "kobo" else None,
        [(name, os.environ.get(name)) for name in flags],
    )
    return hashlib.sha256(repr(inputs).encode()).hexdigest()


def lock_cache(lock: BinaryIO) -> None:
    # Both targets share source checkouts and the network. Closing the file
    # releases the lock, including after exceptions and process termination.
    if os.name == "nt":
        import msvcrt
        import time

        while True:
            try:
                msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
                return
            except PermissionError:
                time.sleep(0.1)
    else:
        import fcntl

        fcntl.flock(lock, fcntl.LOCK_EX)


def build(target: str) -> Path:
    if target not in ("host", "kobo"):
        raise ValueError(f"unknown engine target: {target}")
    out = OUTPUT_ROOT / target
    stamp = out / ".stamp"
    expected = cache_key(target)
    out.mkdir(parents=True, exist_ok=True)
    with (OUTPUT_ROOT / ".build.lock").open("a+b") as lock:
        lock_cache(lock)
        if (
            stamp.is_file()
            and stamp.read_text().strip() == expected
            and all((out / name).is_file() for name in BINARIES.values())
        ):
            return out

        with TemporaryDirectory(dir=OUTPUT_ROOT, prefix=f".{target}-") as scratch:
            work = Path(scratch)
            for key, binary in BINARIES.items():
                BUILDERS[key](target, work / "build" / key, work / binary)
            # Build both engines before replacing either. An interrupted publish
            # must never leave a matching stamp on a mixed pair.
            stamp.unlink(missing_ok=True)
            for binary in BINARIES.values():
                (work / binary).replace(out / binary)
            (work / ".stamp").write_text(expected + "\n")
            (work / ".stamp").replace(stamp)
    return out


def main() -> None:
    import argparse

    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)
    build_parser = subparsers.add_parser("build", help="Build pinned local engines")
    build_parser.add_argument(
        "--target",
        choices=("host", "kobo", "all"),
        default="host",
    )
    args = parser.parse_args()
    if args.command == "build":
        targets = ("host", "kobo") if args.target == "all" else (args.target,)
        for target in targets:
            output = build(target)
            print(f"Built {target} engines in {output}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"Engines: {error}")

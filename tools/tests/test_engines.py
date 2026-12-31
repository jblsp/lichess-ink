import hashlib
import io
import multiprocessing
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import time
import unittest
from unittest.mock import patch

import engines


def cold_build(job: tuple[Path, str]) -> None:
    """Spawn-safe fixture with one shared checkout and network for both targets."""
    root, target = job

    def checkout(work: Path, name: str, url: str, commit: str) -> None:
        (root / "checkout").touch(exist_ok=False)
        time.sleep(0.05)
        (work / ".commit").write_text(commit)

    def compile_engine(target: str, build: Path, output: Path) -> None:
        (root / f"{target}-{output.name}").touch(exist_ok=False)
        engines.ensure_source("clockwork")
        output.write_bytes(engines.cache_net().read_bytes())

    with (
        patch.object(engines, "OUTPUT_ROOT", root),
        patch.object(engines, "SOURCE_ROOT", root / "sources"),
        patch.object(engines, "CACHE", root / "cache"),
        patch.object(engines, "cache_key", return_value=target),
        patch.object(engines, "checkout", checkout),
        patch.object(
            engines, "STOCKFISH_NET", ("net", hashlib.sha256(b"net").hexdigest())
        ),
        patch.object(
            engines.urllib.request, "urlopen", return_value=io.BytesIO(b"net")
        ),
        patch.dict(engines.BUILDERS, dict.fromkeys(engines.BINARIES, compile_engine)),
    ):
        engines.build(target)


class HostBuildTests(unittest.TestCase):
    def test_shared_cold_cache_is_built_once_across_processes(self) -> None:
        with TemporaryDirectory() as temp:
            root = Path(temp)
            with multiprocessing.get_context("spawn").Pool(4) as pool:
                pool.map(
                    cold_build, [(root, target) for target in ("host", "kobo") * 2]
                )
            for target in ("host", "kobo"):
                for name in engines.BINARIES.values():
                    self.assertEqual((root / target / name).read_bytes(), b"net")
                self.assertEqual((root / target / ".stamp").read_text().strip(), target)

    def test_failed_rebuild_keeps_the_previous_pair(self) -> None:
        def builder(target: str, build: Path, output: Path) -> None:
            output.write_text("new")
            if output.name == engines.BINARIES["stockfish"]:
                raise OSError("link failed")

        with (
            TemporaryDirectory() as temp,
            patch.object(engines, "OUTPUT_ROOT", Path(temp)),
            patch.object(engines, "cache_key", return_value="new"),
            patch.dict(engines.BUILDERS, dict.fromkeys(engines.BINARIES, builder)),
        ):
            out = Path(temp) / "kobo"
            out.mkdir()
            for name in (*engines.BINARIES.values(), ".stamp"):
                (out / name).write_text("old")
            with self.assertRaisesRegex(OSError, "link failed"):
                engines.build("kobo")
            self.assertTrue(all(path.read_text() == "old" for path in out.iterdir()))
            self.assertEqual(list(Path(temp).glob(".kobo-*")), [])

    def test_stamp_tracks_toolchain_flags_target_pins_and_patches(self) -> None:
        versions: dict[str, str] = {}

        def identity(command: list[str]) -> tuple[list[str], str]:
            return command, versions.get(command[0], "1")

        with patch.object(engines, "tool_identity", identity):
            host = engines.cache_key("host")
            kobo = engines.cache_key("kobo")
            self.assertNotEqual(host, kobo)
            for name in ("CXX", "CXXFLAGS", "LDFLAGS", "EXTRACXXFLAGS", "SDKROOT"):
                with self.subTest(name=name), patch.dict(os.environ, {name: "changed"}):
                    self.assertNotEqual(engines.cache_key("host"), host)
            for name in ("zig", "make"):
                with patch.dict(versions, {name: "2"}):
                    self.assertNotEqual(engines.cache_key("kobo"), kobo)
            with patch.dict(engines.PINS, {"lps": ("source", "changed")}):
                self.assertNotEqual(engines.cache_key("kobo"), kobo)
            with patch.object(engines, "STOCKFISH_NET", ("new", "network")):
                self.assertNotEqual(engines.cache_key("kobo"), kobo)
            with patch.object(engines, "file_hash", return_value="changed"):
                self.assertNotEqual(engines.cache_key("kobo"), kobo)

    def test_host_make_arch(self) -> None:
        for system, machine, expected in (
            ("linux", "aarch64", "armv8"),
            ("linux", "ARM64", "armv8"),
            ("darwin", "arm64", "apple-silicon"),
            ("darwin", "AARCH64", "apple-silicon"),
            ("linux", "AMD64", "x86-64-modern"),
            ("darwin", "x86_64", "x86-64-modern"),
            ("linux", "riscv64", "general-64"),
        ):
            with (
                self.subTest(system=system, machine=machine),
                patch.object(engines.sys, "platform", system),
                patch.object(engines.platform, "machine", return_value=machine),
                patch.object(engines, "ensure_source"),
                patch.object(engines, "copy_source", return_value=Path("build")),
                patch.object(engines, "apply_patch"),
                patch.object(engines, "cache_net"),
                patch.object(engines.shutil, "copy2"),
                patch.object(engines, "run") as run,
            ):
                engines.build_stockfish("host", Path("build"), Path("out"))
                self.assertIn(f"ARCH={expected}", run.call_args.args[0])
                self.assertEqual(
                    "mac_target_flags=-mmacosx-version-min=11.0 -arch arm64"
                    in run.call_args.args[0],
                    expected == "apple-silicon",
                )

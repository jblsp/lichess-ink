"""Exercise deployment on temporary volumes, never on a connected reader."""

import json
import os
import struct
import subprocess
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch
from zipfile import ZipFile

import kobo

NOTICES = "Lichess Ink Clockwork Stockfish shakmaty"


class DeploymentTests(unittest.TestCase):
    def setUp(self) -> None:
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.mount = self.root / "run/media/user/Kobo Reader"
        (self.mount / ".kobo").mkdir(parents=True)
        self.stage = self.root / "stage"
        for path in kobo.FILES:
            (self.stage / path.parent).mkdir(parents=True, exist_ok=True)
            (self.stage / path).write_bytes(b"new " + path.name.encode())

    def test_zerover_release_matches_the_reader_version(self) -> None:
        for tag in (None, "0.12.3", "v0.12.3"):
            kobo.check_release_version("0.12.3", tag)
        with self.assertRaisesRegex(SystemExit, "ZeroVer"):
            kobo.check_release_version("1.0.0", "v1.0.0")
        with self.assertRaisesRegex(SystemExit, "does not match"):
            kobo.check_release_version("0.12.3", "v0.12.4")

    def test_source_includes_pinned_inputs_and_only_compiled_crates(self) -> None:
        crate = self.root / "example-1.0"
        crate.mkdir()
        manifest = crate / "Cargo.toml"
        manifest.write_text("[package]")
        os.utime(manifest, (0, 0))
        messages = "\n".join(
            json.dumps({"reason": "compiler-artifact", "manifest_path": str(path)})
            for path in [kobo.ROOT / "app/Cargo.toml", manifest, manifest]
        )
        dependencies = kobo.licenses.crates(messages)
        self.assertEqual(dependencies, [crate])
        engine = self.root / "target/engines/sources/test"
        engine.mkdir(parents=True)
        (engine / ".commit").write_text("pin")
        net = self.root / "network.nnue"
        net.write_bytes(b"net")
        (self.root / "Cargo.lock").touch()
        archive = self.root / "source.zip"
        with (
            patch.object(kobo.licenses, "ROOT", self.root),
            patch.object(kobo.engines, "SOURCE_ROOT", engine.parent),
            patch.object(kobo.engines, "PINS", {"test": "pin"}),
            patch.object(kobo.engines, "ensure_source", return_value=engine),
            patch.object(kobo.engines, "cache_net", return_value=net),
            patch.object(
                kobo.subprocess,
                "run",
                return_value=subprocess.CompletedProcess([], 0, stdout="Cargo.lock\0"),
            ),
        ):
            kobo.licenses.source_archive(archive, dependencies)
        with ZipFile(archive) as package:
            self.assertCountEqual(
                package.namelist(),
                [
                    "Cargo.lock",
                    "target/engines/sources/test/.commit",
                    "network.nnue",
                    "crates/example-1.0/Cargo.toml",
                ],
            )

    def test_device_features_are_resolved_independently(self) -> None:
        for device in kobo.BUILDS:
            result = subprocess.run(
                [
                    "cargo",
                    "tree",
                    "--locked",
                    "--depth",
                    "0",
                    "--edges",
                    "normal",
                    "--format",
                    "{f}",
                    "--no-default-features",
                    "--features",
                    device,
                ],
                cwd=kobo.ROOT,
                capture_output=True,
                text=True,
                check=True,
            )
            features = set(result.stdout.strip().split(","))
            self.assertTrue({"kobo", "network", "local-engine"} <= features)
            self.assertEqual("color" in features, device == "generic-linux")
            self.assertFalse({"preview", "development"} & features)

    def test_non_development_checks_use_separate_features_and_arm_tools(self) -> None:
        with (
            patch.dict(os.environ, clear=True),
            patch.object(kobo.subprocess, "run") as run,
        ):
            kobo.check_targets()
        self.assertEqual(len(run.call_args_list), 2 * len(kobo.BUILDS))
        for index, (device, (target_dir, _)) in enumerate(kobo.BUILDS.items()):
            arm, host = run.call_args_list[2 * index : 2 * index + 2]
            for call in (arm, host):
                args = call.args[0]
                self.assertIn("--locked", args)
                self.assertIn("--no-default-features", args)
                self.assertEqual(args[args.index("--features") + 1], device)
                self.assertEqual(args[args.index("--target-dir") + 1], target_dir)
                self.assertEqual(args[args.index("--bin") + 1], "kobo")
            self.assertEqual(arm.args[0][1], "check")
            self.assertIn(kobo.TARGET, arm.args[0])
            self.assertEqual(
                arm.kwargs["env"][f"CC_{kobo.TARGET}"],
                "zig cc -target arm-linux-musleabihf",
            )
            self.assertEqual(arm.kwargs["env"]["CRATE_CC_NO_DEFAULTS"], "1")
            self.assertEqual(host.args[0][1], "test")
            self.assertEqual(
                host.args[0][host.args[0].index("--test") + 1], "reader_diagnostics"
            )
            self.assertNotIn("--target", host.args[0])
            self.assertNotIn("env", host.kwargs)

    def test_verify_rejects_wrong_architecture_stale_archive_and_extra_files(
        self,
    ) -> None:
        header = bytearray(
            struct.pack(
                "<16sHHIIIIIHHHHHH",
                b"\x7fELF\x01\x01\x01",
                2,
                40,
                1,
                84,
                52,
                0,
                0x05000400,
                52,
                32,
                1,
                0,
                0,
                0,
            )
        )
        header += struct.pack("<8I", 1, 0, 0, 0, 88, 88, 5, 4) + b"code"
        for path in kobo.BINARIES:
            (self.stage / path).write_bytes(header)
            (self.stage / path).chmod(0o755)
        for path, name in (
            (kobo.LAUNCHER, "launch.sh"),
            (kobo.MENU, "nickelmenu.conf"),
        ):
            (self.stage / path).write_bytes(
                (kobo.ROOT / "tools/kobo" / name).read_bytes()
            )
        (self.stage / kobo.NOTICES).write_text(NOTICES)
        with ZipFile(self.root / kobo.ARCHIVE, "w") as package:
            for path in kobo.FILES:
                package.write(self.stage / path, path)
        with patch.dict(kobo.BUILDS, {"generic-linux": (self.root, self.stage)}):
            kobo.verify_stage("generic-linux")
            app = self.stage / kobo.APP
            app.write_bytes(header[:-1])
            self.assertFalse(kobo.static_arm_binary(app))
            app.write_bytes(header[:52] + b"\x03" + header[53:])  # PT_INTERP
            self.assertFalse(kobo.static_arm_binary(app))
            app.write_bytes(header + b"stale")
            with self.assertRaisesRegex(SystemExit, "archive differs"):
                kobo.verify_stage("generic-linux")
            header[18] = 62  # EM_X86_64
            app.write_bytes(header)
            with self.assertRaisesRegex(SystemExit, "ARM"):
                kobo.verify_stage("generic-linux")
            (self.stage / "debug.log").touch()
            with self.assertRaisesRegex(SystemExit, "unexpected staged"):
                kobo.verify_stage("generic-linux")

    def test_build_profiles_stage_separately_and_strip_only_transfer_copies(
        self,
    ) -> None:
        builds = {
            name: (self.root / f"cargo-{name}", self.root / name)
            for name in kobo.BUILDS
        }
        for paths in zip(*kobo.BUILDS.values(), strict=True):
            self.assertEqual(len(set(paths)), len(kobo.BUILDS))
        self.assertEqual(kobo.BUILDS["libra2"][1], kobo.STAGE)

        def run(args: list, **kwargs: object) -> subprocess.CompletedProcess:
            if args[0] == "cargo":
                self.assertEqual(args[args.index("--profile") + 1], "reader")
                self.assertIn("--no-default-features", args)
                self.assertEqual(args[args.index("--features") + 1], expected_features)
                self.assertEqual(args[-1], builds[device][0])
            elif args[0] != "rustc":
                self.assertEqual(
                    args[0], Path("/rust/lib/rustlib/host/bin/rust-objcopy")
                )
                env = kwargs["env"]
                assert isinstance(env, dict)
                self.assertEqual(env["LD_LIBRARY_PATH"], "/rust/lib:/existing")
                self.assertEqual(args[1], "--strip-all")
                if args[3].name == kobo.APP.name:
                    self.assertEqual(
                        args[2], builds[device][0] / kobo.TARGET / "reader/kobo"
                    )
                self.assertNotEqual(args[2], args[3])
                args[3].write_text(device)
            return subprocess.CompletedProcess(
                args, 0, stdout="/rust/lib/rustlib/host/lib\n/rust\n"
            )

        with (
            patch.dict(kobo.BUILDS, builds),
            patch.object(kobo.sys, "platform", "linux"),
            patch.dict(os.environ, LD_LIBRARY_PATH="/existing"),
            patch.object(kobo.engines, "build", return_value=self.root),
            patch.object(kobo.licenses, "crates", return_value=[]),
            patch.object(kobo.licenses, "notices", return_value=NOTICES),
            patch.object(kobo.licenses, "source_archive") as source_archive,
            patch.object(kobo.subprocess, "run", side_effect=run),
        ):
            for device in builds:
                expected_features = f"{device},development"
                kobo.build(device)
            device = expected_features = "generic-linux"
            with patch.object(kobo, "verify_stage"):
                kobo.build(device, release=True)
            self.assertTrue((self.root / "reader-release" / kobo.ARCHIVE).is_file())
        with ZipFile(self.root / "lichess-ink-generic-linux-armv7.zip") as package:
            source_archive.assert_not_called()
            self.assertEqual(package.read(str(kobo.NOTICES)), NOTICES.encode())
            self.assertCountEqual(
                package.namelist(), [str(path) for path in kobo.FILES]
            )
            self.assertEqual(package.read(str(kobo.APP)), b"generic-linux")
        for device, (_, stage) in builds.items():
            for path in kobo.BINARIES:
                self.assertEqual((stage / path).read_text(), device)

    def test_nested_mount_and_ambiguous_readers(self) -> None:
        self.assertEqual(kobo.find_mount(self.root), self.mount)
        other = self.root / "Volumes/Second"
        (other / ".kobo").mkdir(parents=True)
        with self.assertRaisesRegex(SystemExit, "KOBO_MOUNT"):
            kobo.find_mount(self.root)
        kobo.install(self.stage, other)
        self.assertTrue((other / kobo.APP).is_file())
        self.assertFalse((self.mount / ".adds").exists())

    def test_missing_marker_does_not_create_files(self) -> None:
        (self.mount / ".kobo").rmdir()
        with self.assertRaisesRegex(SystemExit, "Connect"):
            kobo.find_mount(self.root)
        with self.assertRaisesRegex(SystemExit, "Not a Kobo"):
            kobo.install(self.stage, self.mount)
        self.assertFalse((self.mount / ".adds").exists())

    def test_upgrade_preserves_logs_settings_and_other_entries(self) -> None:
        app = self.mount / kobo.APP
        menu = self.mount / kobo.MENU
        app.parent.mkdir(parents=True)
        menu.parent.mkdir()
        app.write_bytes(b"old app")
        menu.write_bytes(b"old entry")
        old_engine = self.mount / kobo.ENGINES / kobo.ENGINE_NAMES[0]
        old_engine.parent.mkdir(parents=True)
        old_engine.write_bytes(b"old engine")
        keep = [
            app.parent / name
            for name in ("launch.log", "previous.log", "settings.toml")
        ]
        keep.append(menu.parent / "other-entry")
        for path in keep:
            path.write_bytes(b"preserve")
        kobo.install(self.stage, self.mount)
        for path in kobo.FILES:
            self.assertEqual(
                (self.mount / path).read_bytes(), (self.stage / path).read_bytes()
            )
        for path in keep:
            self.assertEqual(path.read_bytes(), b"preserve")

    def test_incomplete_stage_leaves_old_app_intact(self) -> None:
        app = self.mount / kobo.APP
        app.parent.mkdir(parents=True)
        app.write_bytes(b"old app")
        for path in kobo.FILES[1:]:
            with self.subTest(missing=path):
                staged = self.stage / path
                staged.unlink()
                with self.assertRaisesRegex(SystemExit, "build-kobo"):
                    kobo.install(self.stage, self.mount)
                self.assertEqual(app.read_bytes(), b"old app")
                staged.touch()

    def test_installed_launcher_runs_in_app_dir_without_capturing_raw_streams(
        self,
    ) -> None:
        app = self.stage / kobo.APP
        app.write_text(
            "#!/bin/sh\necho output\necho diagnostic >&2\necho ran > launched\n"
        )
        app.chmod(0o755)
        launcher = self.stage / kobo.LAUNCHER
        launcher.write_bytes((kobo.ROOT / "tools/kobo/launch.sh").read_bytes())
        kobo.install(self.stage, self.mount)
        command = ["/bin/sh", str(self.mount / kobo.LAUNCHER)]
        directory = self.mount / kobo.APP.parent
        # Even a log path that cannot be opened must not prevent launch.
        (directory / "launch.log").mkdir()
        result = subprocess.run(command, cwd=self.root, capture_output=True, check=True)
        self.assertEqual(result.stdout + result.stderr, b"")
        self.assertEqual((directory / "launched").read_text(), "ran\n")
        self.assertFalse((directory / "previous.log").exists())

    def test_missing_eject_tool_reports_completed_copy(self) -> None:
        with (
            patch.dict(os.environ, PATH=str(self.root)),
            self.assertRaisesRegex(SystemExit, "Deployed .*Eject manually"),
        ):
            kobo.eject(self.mount)

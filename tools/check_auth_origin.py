"""Exercise reader and sign-in page relay selection offline."""

import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
CHECK = ["cargo", "check", "--offline", "--locked", "--quiet"]
APP = [*CHECK, "--features", "preview", "--bin", "ink-preview"]
KEY = "LICHESS_INK_AUTH_ORIGIN"
INVALID = (
    None,
    "",
    "http://relay.example.org",
    "https://relay.example.org/",
    "https://user@relay.example.org",
    "https://relay.example.org/path",
    "https://relay.example.org?q",
    "https://relay.example.org#fragment",
)


def check_invalid(command: list[str]) -> None:
    env = os.environ.copy()
    for origin in INVALID:
        if origin is None:
            env.pop(KEY, None)
        else:
            env[KEY] = origin
        try:
            subprocess.run(
                command, cwd=ROOT, env=env, check=True, capture_output=True, text=True
            )
        except subprocess.CalledProcessError as error:
            output = error.stdout + error.stderr
            if KEY not in output or (
                "bare HTTPS" not in output and "through mise" not in output
            ):
                sys.exit(f"Unexpected failure checking {origin!r}:\n{output}")
        else:
            sys.exit(f"{command} accepted invalid {KEY}={origin!r}")


def main() -> None:
    check_invalid(APP)
    check_invalid(["node", "auth/origin.ts"])
    env = os.environ.copy()
    env.pop(KEY, None)
    subprocess.run(
        [*CHECK, "--no-default-features", "--lib"], cwd=ROOT, env=env, check=True
    )

    # Keep alternate origins out of the deployment staging directory.
    with TemporaryDirectory() as directory:
        root = Path(directory)
        build = ["npm", "run", "build", "--prefix", "site", "--", "--outDir", directory]
        check_invalid(build)
        for origin in (os.environ[KEY], "https://staging.example.org:8443"):
            env[KEY] = origin
            subprocess.run(APP, cwd=ROOT, env=env, check=True)
            subprocess.run(
                ["mise", "exec", "--", *build], cwd=ROOT, env=env, check=True
            )
            if not any(
                origin in script.read_text() for script in root.glob("assets/*.js")
            ):
                sys.exit("Pages staged an unexpected auth origin")


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"Auth origin check: {error}")

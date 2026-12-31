# Host automation

Keep host automation here and public tasks in the root `mise.toml`. Use mise-pinned Python, the standard library, type hints and `subprocess.run` with argument lists and `check=True`. Never use a shell for host automation. Use JavaScript for Node integrations. Use NickelMenu commands on the reader and never require Python there.

Follow the [app guides](../app/AGENTS.md) for preview, chess parity, engines, device builds and deployment. Node and chessops are development references only for chess parity. For origin validation follow the [shared sign-in checks](../auth/AGENTS.md#shared-sign-in-checks).

`mise run check` includes the Python tests in `tools/tests/`. Check the affected component's tasks when changing their implementation.

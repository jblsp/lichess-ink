# GitHub Pages

Keep Pages sources, assets, build configuration and tests here. The site may keep its own artwork copies. Use JavaScript for browser and Node integrations. For sign-in contract or origin changes follow the [shared checks](../auth/AGENTS.md#shared-sign-in-checks).

Keep Pages minimal, mostly monochrome and E Ink themed with restrained optional accents. Allow as many pages as needed. Omit the navigation bar. Make Home read like the project README, ideally sharing its content. Link normally to a separate installer. Defer the logo. The intended installer uses desktop Chrome or Edge with a Kobo over USB, preserves NickelMenu configuration and adds a standalone entry.

Run `mise run setup-site` when dependencies are needed. For browser or Pages changes run `mise run test-site` and `mise run build-site`. Inspect staging under `target/pages/`.

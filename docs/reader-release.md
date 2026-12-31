# Reader packages

Open **Preferences → About** for the license summary.
Both builds install the same file layout. Each build collects notices from its
Cargo artifacts, bundled artwork, fonts, engines and runtime libraries.

## Rebuild from lichess-ink-source.zip

Extract the archive, enter its root and run the following with mise, Git,
Make and patch installed. Review the mise configuration before trusting it.

```sh
mise trust
mise install
mise run setup-arm
mise run package-release --binary-only
```

The archive contains the project, lockfile, build scripts, engine patches,
pinned engine sources under `target/engines/sources`, and Stockfish network
under `target/engines/cache`. Keep these directories when building. The
`crates/` directory contains the Rust dependency sources for inspection.
Cargo uses the locked registry versions and may need network access.

## Release versions

Reader releases follow [ZeroVer](https://0ver.org/). Keep the major version
at zero. Use the package version in `app/Cargo.toml` for both the About screen
and the release tag. For example, version `0.1.0` accepts `0.1.0` or `v0.1.0`.
When changing the version, update the reader entry in `Cargo.lock` too.
Builds with the `development` feature append `-dev` in About and diagnostics
(for example, `0.1.0-dev`). Keep the suffix out of the manifest and release tag.

## Prepare a release

Run `mise run package-release` from a clean checkout to build and verify
the generic reader package and create its matching source archive under
`target/reader-release/`.
Run **Draft reader release** manually against the release tag to attach
both ZIPs to a GitHub draft. Review both before publishing. Keep the source
download available alongside the binary at no charge.

The release excludes development diagnostics and retains the Kobo firmware
guard. Before distribution, confirm permission for Clockwork's pinned
`lps` headers. The pinned checkout contains no explicit license file.

# Branches and commits

## Branch names

Use this project's purpose-only variant of [Conventional Branch v1.1.0](https://conventionalbranch.org/). Keep `main` as the only trunk branch.

- Name work branches `<type>/<description>`. Choose exactly one of `feat`, `fix`, `refactor`, `perf`, `test`, `docs` or `chore` by the primary purpose of the change. Never identify the author, agent or vendor in the branch name.
- Use short lowercase ASCII words and numbers separated by single hyphens. Dots are allowed within words for versions. Include the issue number first when available, as in `fix/123-panel-refresh`.
- Check local and remote branches before creating one. Never overwrite or repurpose an unrelated branch.
- CI checks branch pushes and pull request source names using [Commit Check](../commit-check.toml). Its built-in trunk and automation exceptions are reserved for those uses. With Commit Check installed, run `commit-check --branch` to validate the current branch.

## Commit history

- Keep each commit focused, buildable and tested. Include matching tests and documentation. Separate independent fixes, mechanical edits and behavior-preserving refactors.
- Follow [Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/) using the commit types in [commit-check.toml](../commit-check.toml). Write a concise imperative description with an optional subsystem scope, as in `fix(kobo): restore the panel after exit`. Mark breaking changes with `!` or a `BREAKING CHANGE:` footer. Explain non-obvious motivation, constraints and trade-offs in the body.
- CI checks every commit message in a pull request and only the tip of each branch push, including pushes to `main`. Merge commits are allowed.

# Cloudflare auth Worker

Keep Worker code and tests here. Use strict TypeScript with erasable syntax so Node can run the tests and origin check directly.

Run `mise run setup-auth` when dependencies are needed and `mise run test-auth` after Worker changes. For deployment see the [Worker deployment guide](../docs/deploy-auth.md). Pages deploys separately.

## Shared sign-in checks

Keep the production relay origin in [mise.toml](../mise.toml). For pairing protocol or origin changes check the default and overrides across the reader, Pages and Worker deployment.

Run `mise run check-auth-origin`, `mise run test-auth`, `mise run test-site` and `mise run build-site`. Verify deployment configuration with `mise run deploy-auth -- --dry-run`. Follow the [app checks](../app/.agents/testing.md#checks-by-change) for affected reader behavior.

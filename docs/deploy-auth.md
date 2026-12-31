# Deploy the auth Worker

The reader, Pages and Worker deployment share `LICHESS_INK_AUTH_ORIGIN` from
[mise.toml](../mise.toml). Use mise tasks or `mise exec --` for local builds.
Direct network-enabled Cargo and Vite builds require the variable to be set.

## Local development

Run `mise run setup-site` and `mise run setup-auth` once. Start either server with
`mise run dev-site` or `mise run dev-auth`. To start both, run
`mise run dev-site ::: dev-auth`.

Open [the site](http://127.0.0.1:5173/) using that exact origin. Before testing
sign-in, visit [Worker health](https://127.0.0.1:8787/health) to handle any
browser warning about Wrangler's self-signed certificate. Ctrl+C stops both servers.

The site targets the local Worker. `mise run dev-tool` launches the desktop
Developer Tools independently and keeps the configured reader origin.

## Deployment

From the repo root, use the Cloudflare account that owns the Worker:

```sh
mise run setup-auth
mise run test-auth
mise exec -- npm exec --prefix auth -- wrangler login  # first time only
mise run deploy-auth -- --dry-run
mise run deploy-auth
mise exec -- sh -c 'curl -fsS "$LICHESS_INK_AUTH_ORIGIN/health"'
```

Use the deployment task because it validates the origin and supplies Wrangler's
`RELAY_ORIGIN` binding for OAuth callbacks. Expect `{"status":"ok"}` from the
health check. Wrangler provisions the Durable Object and rate limiter. No OAuth
secret is needed.

For staging, set a bare HTTPS origin before running mise, for example
`LICHESS_INK_AUTH_ORIGIN=https://staging.example.org mise run build-site`.
This changes the callback origin, not the Worker that Wrangler deploys to.
Pages deploys separately and accepts the same override as a GitHub repository variable.

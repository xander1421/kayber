# Kayber web accounts

The canonical app runs at https://www.alexpruteanu.cloud/kayber/. Mirrors send sign-in there. Browser storage is origin-specific. To move guest results between sites, download them under **Backups**, then restore on the target site.

## Data and recovery

* Guest history stays separate until you choose **Import guest history**. Use the same provider and identity on each device. Creating another passkey creates another account. Keep your passkey in a synced password manager.
* The browser syncs completed lesson results on sign-in, after practice and when returning to the tab. Use the account sync button to retry after connectivity or rate-limit errors. Keep a local file before clearing browser storage. Settings and desktop profiles stay local.
* The directory stores a digest of the provider identity or a passkey public credential, plus session and sign-in state. Sessions last 30 days. Each account has its own SQLite Durable Object for up to 10,000 results. Sync exchanges up to 25 per batch and skips duplicate timestamps. Local resets do not delete server copies. **Account → Manage account data** allows account deletion. Other devices and downloaded files may retain local copies.
* Free sync and JSON exports are separate from passphrase-encrypted Pro backups and billing. Deleting an account does not cancel a subscription.

## Deployment

Run `npm ci` here with a recent Node.js and an authenticated Wrangler CLI. Configure the origin and route in wrangler.toml and the official site in ../web/account.js if changing domains. Register web OAuth clients with these exact callbacks.

| Provider | Callback | Wrangler secrets |
| --- | --- | --- |
| Google | https://www.alexpruteanu.cloud/kayber/api/callback/google | GOOGLE_ID, GOOGLE_SECRET |
| GitHub | https://www.alexpruteanu.cloud/kayber/api/callback/github | GITHUB_ID, GITHUB_SECRET |
| Discord (optional) | https://www.alexpruteanu.cloud/kayber/api/callback/discord | DISCORD_ID, DISCORD_SECRET |

Deploy with `wrangler deploy` and set each secret with `wrangler secret put NAME`. Providers only appear once both values exist. GitHub needs no repository permissions. Google uses openid. Passkeys use the site hostname. Build frontend with `make web` from the repository root and serve dist/ at /kayber/ with the API route taking precedence.

Set COUNT_TOKEN to a random secret and store the same value via Linux Secret Service with `secret-tool store --label="Kayber Production count" application kayber environment production purpose count`. Paste the value at the prompt. Run `node accounts/count.mjs` from the repository root for registered accounts by provider. This measures accounts, not unique people or active players. The 30 ms CPU limit and 60 requests per minute per IP at each Cloudflare location do not cap total spend.

## Local passkey test

From accounts/ with Wrangler installed, start an isolated local Worker.

```sh
npm ci
mkdir -p .wrangler
sed '/^routes/d;s@https://www.alexpruteanu.cloud@http://localhost:18793@;s@main = "worker.js"@main = "../worker.js"@' wrangler.toml > .wrangler/local.toml
wrangler dev --config .wrangler/local.toml --local --ip 127.0.0.1 --port 18793
```

In another terminal from accounts/, use Chromium at /usr/bin/chromium and Playwright.

```sh
npm install --no-save --package-lock=false playwright
node test-passkeys.cjs
```

Expected output is `[ true, null, 1 ]`. The virtual authenticator registers, syncs duplicate records, signs out, signs back in, checks the saved record and deletes the test account.

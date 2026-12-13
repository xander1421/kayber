# Optional web checkout and progress backups

Official web hosts load the catalog when Settings or Support opens. An empty catalog keeps all presets free and hides checkout. Local builds and static mirrors skip billing requests. The native clients use no payment SDK. The Worker needs no access to the race service. Never configure the checkout origin to run external ad scripts.

## Test setup

1. In [Dodo test mode](https://app.dodopayments.com/) create two recurring products (USD 2.99 monthly and USD 24 annually) and two one-time products (USD 39 founding supporter and USD 4 switch/color bundle). These are suggested test prices. Match the amounts in web/support.js. Attach an automatically emailed [license key](https://docs.dodopayments.com/features/license-keys) entitlement to each. Use an unlimited activation count. Enable customer self-service cancellation and verify the receipt links.
2. In this directory run `npm ci && npm test`. Set DODO_PAYMENTS_API_KEY to your **test** key in ignored .dev.vars. Add MONTHLY_ID, ANNUAL_ID, FOUNDER_ID and COLORS_ID for the corresponding test product IDs. Missing products stay hidden. Run `wrangler dev --port 8787`.
3. Set endpoint in web/support.js to http://127.0.0.1:8787 locally. Run `make serve` at the project root. Visit http://127.0.0.1:8080/#support. Complete a sandbox checkout. Enter the emailed key. No access is granted by a redirect. On each operation the Worker temporarily activates and releases a seat and checks its product against the configured list. A failed release can leave an instance on the license. For guests, the browser holds the key in memory until sign-out or reload.
4. Verify rejection of refunded or expired licenses, renewal and cancellation, test product prices, and that a color-only key cannot read or write backups. Test backup merge on a second browser. Repeat with the wrong passphrase and a stale writer. Restore the empty endpoint before publishing public builds.

## Data and boundaries

Manual backups contain lesson results including timing, errors and key pairs. They exclude settings, file contents and local code drills. The browser compresses history and encrypts it with AES-GCM using a separate passphrase. Losing that passphrase makes the backup unreadable. Merge keeps the local result for duplicate timestamps. Each license ID has one versioned snapshot, less than 1 MB encoded and 16 MB before compression. Delete before a license expires. Plan changes may issue a different key, so merge first. Use Settings to export a local copy.

Before any live rollout confirm final price and benefits, merchant verification, customer terms, privacy, retention and support process. Use separate test and live Worker names and storage. Configure provider and Cloudflare request limits, watch spend and verify backup deletion. The CPU setting limits individual requests only. Set Worker secrets with wrangler secret put. Set DODO_PAYMENTS_ENVIRONMENT to live_mode only for the separately verified live deployment. No real checkout or spending cap was tested here.

### Hosted links without merchant secrets

Use `HOSTED_LINKS = "true"` in Worker variables to use Dodo's hosted product links instead of creating dynamic checkout sessions. The Worker selects the correct checkout hostname from the environment and product ID from the allowlist. This path uses the [public license endpoints](https://docs.dodopayments.com/features/license-keys) and does not need a merchant API key or a webhook. The hosted link flow requires the emailed license once per account or once per guest session. No purchase can be inferred from the return URL. Keep product IDs, Worker names and backup storage separate between live and test configurations. Check the return URL and price on each hosted checkout before enabling it in the web client.

Production uses `wrangler deploy --env production` in this directory. Set only confirmed product IDs under `env.production.vars` and use a separate staging Worker for tests. When the catalog is empty all purchase and license operations fail closed. The production Worker has a 30 requests per minute per IP rate limit and a 10 ms CPU limit per invocation. Neither is an account spending cap. Web color access is a convenience control in an open-source client. Backup authorization is enforced independently on the Worker.

### Signed-in checkout

The canonical site sends authenticated billing requests to the accounts Worker. Its SUPPORT service binding forwards license checks and encrypted backup operations to the existing support Worker. One linked key per account is encrypted with AES-GCM under LICENSE_WRAP_KEY and bound to the account ID. Keep that secret stable. Users can unlink without cancelling billing, then restore with the receipt. Deleting an account removes the link. Encrypted backup deletion remains separate.

For a new deployment, set a random LICENSE_WRAP_KEY once with Wrangler in accounts/. Without a merchant credential, signed-in customers use hosted checkout and link a receipt key once. To enable automatic activation, run `wrangler secret put DODO_PAYMENTS_API_KEY` in **accounts/** with a key matching the configured environment. Set **Checkout Sessions** to **Write**, **Payments** to **Read** and **License Keys** to **Read**. Leave other permissions off. A successful price preview alone does not verify session creation. Keep product IDs consistent in both Wrangler files. Use separate test products, host, storage and SUPPORT binding for staging.

The Worker tracks the latest checkout session for up to 24 hours. Returning to Kayber or selecting **Check payment** checks Dodo's session, successful payment and matching active license before linking. A redirect alone grants nothing. Use the receipt if a checkout is superseded or delayed. Run `node --test accounts/billing.test.js` and `npm test --prefix support` from the repository root.

# Optional web checkout and progress backups

Public builds leave the endpoint empty. This keeps the app offline-capable, renders all presets and makes no billing requests. The native clients use no payment SDK. The Worker needs no access to the race service. Never configure the checkout origin to run external ad scripts.

## Test setup

1. In [Dodo test mode](https://app.dodopayments.com/) create two recurring products (USD 2.99 monthly and USD 24 annually) and two one-time products (USD 39 founding supporter and USD 4 switch/color bundle). These are suggested test prices. Match the amounts in web/support.js. Attach an automatically emailed [license key](https://docs.dodopayments.com/features/license-keys) entitlement to each. Use an unlimited activation count. Enable customer self-service cancellation and verify the receipt links.
2. In this directory run `npm ci && npm test`. Set DODO_PAYMENTS_API_KEY to your **test** key in ignored .dev.vars. Add MONTHLY_ID, ANNUAL_ID, FOUNDER_ID and COLORS_ID for the corresponding test product IDs. Missing products stay hidden. Run `wrangler dev --port 8787`.
3. Set endpoint in web/support.js to http://127.0.0.1:8787 locally. Run `make serve` at the project root. Visit http://127.0.0.1:8080/#support. Complete a sandbox checkout. Enter the emailed key. No access is granted by a redirect. On each operation the Worker temporarily activates and releases a seat and checks its product against the configured list. A failed release can leave an instance on the license. The browser holds the key in memory until sign-out or reload.
4. Verify rejection of refunded or expired licenses, renewal and cancellation, test product prices, and that a color-only key cannot read or write backups. Test backup merge on a second browser. Repeat with the wrong passphrase and a stale writer. Restore the empty endpoint before publishing public builds.

## Data and boundaries

Manual backups contain lesson results including timing, errors and key pairs. They exclude settings, file contents and local code drills. The browser compresses history and encrypts it with AES-GCM using a separate passphrase. Losing that passphrase makes the backup unreadable. Merge keeps the local result for duplicate timestamps. Each license ID has one versioned snapshot, less than 1 MB encoded and 16 MB before compression. Delete before a license expires. Plan changes may issue a different key, so merge first. Use Settings to export a local copy.

Before any live rollout confirm final price and benefits, merchant verification, customer terms, privacy, retention and support process. Use separate test and live Worker names and storage. Configure provider and Cloudflare request limits, watch spend and verify backup deletion. The CPU setting limits individual requests only. Set Worker secrets with wrangler secret put. Set DODO_PAYMENTS_ENVIRONMENT to live_mode only for the separately verified live deployment. No real checkout or spending cap was tested here.

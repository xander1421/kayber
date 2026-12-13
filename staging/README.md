# Local staging

Run `make staging` from the repo root with Wrangler, the web build tools and both Worker dependency sets installed. Open [Kayber staging](http://localhost:18793/kayber/#support). Use the exact localhost address for passkeys. Stop with Ctrl+C in the server terminal.

This runs the compiled web app, accounts, backups and multiplayer Workers on loopback. Wrangler stores local data under staging/.wrangler/. The staging bundle replaces the Dodo SDK with a local simulator. No provider keys, live OAuth accounts, Cloudflare deployment or payment methods are needed. Do not deploy this simulator or enter a real key. External links such as Keychron still open their usual websites.

1. Create a local passkey account, then open Kayber Pro.
2. Select a plan and simulate payment. Return to Kayber and reload to check that the linked plan persists. Guests can copy the simulated receipt key and use Restore a purchase.
3. For Pro, save and merge an encrypted backup. Check rejection of a wrong passphrase. Unlink the purchase to try another plan.

With Playwright available to Node and Chromium at /usr/bin/chromium (or set CHROMIUM), run `node staging/test.cjs` from a second terminal. The test uses a virtual passkey and removes its own account. It checks guest cancellation, Pro activation, reload, backup recovery and outbound browser requests. This does not test Dodo's hosted UI, external identity providers or real payment processing.

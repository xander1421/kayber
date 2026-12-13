# Kayber staging

Install Wrangler, Rust web tools and Chromium. From the repo root run `npm ci --prefix accounts`, `npm ci --prefix support` and `npm ci --prefix staging`. Set CHROMIUM if the executable is outside /usr/bin/chromium. Use one command at a time on the same machine.

| Command | What happens |
| --- | --- |
| `make staging` | Builds the app and starts [interactive staging](http://localhost:18793/kayber/#account). Stop with Ctrl+C. |
| `make staging-check` | Starts disposable storage, simulated OAuth and payment providers, and a loopback WebTransport server. Runs tests and records SHA-256 hashes on success. |
| `make promote` | Checks the current binaries and web assets against the successful run and packages them in target/promoted under a content hash. No network publication. |

The app serves HTML, WebAssembly and account requests over local HTTP. Race traffic uses WebTransport over HTTP/3 on UDP 4433 with an ephemeral certificate pin inserted into the local HTML. Use localhost, not an IP alias. The Rust service binds to loopback even when the shell has production certificate settings. Interactive Wrangler data lives under staging/.wrangler/. The local simulator replaces Dodo for both modes. Prices in values.json are in USD cents. No card or live key is used. External links such as Keychron still open their usual websites.

## Interactive sign-in

Use distinct OAuth registrations for staging. Google stays in Testing. GitHub needs no repository permissions. Only the following redirect URLs belong on these registrations.

- Google uses `http://localhost:18793/kayber/api/callback/google`.
- GitHub uses `http://localhost:18793/kayber/api/callback/github`.

On Linux, staging/keychain.py looks up a Secret Service entry with attributes `application kayber environment staging purpose oauth`. Its password is a JSON object with the Google client download under `google` and GitHub App manifest conversion response under `github`. The launcher checks the Google redirect and GitHub app name and passes only client IDs and secrets to Wrangler through a memory file. Keep the vault unlocked during launch. Without the entry, local passkeys work. Never copy live credentials into the local configuration.

Sign in, select a plan and simulate payment. Return to Kayber and reload. Check the linked plan, save an encrypted backup, then merge it in another browser signed in with the same identity. Guests can use the simulated receipt key.

## Isolation and release

Automated checks use a separate Wrangler config directory and temporary state. Playwright intercepts the two authorization redirects. Test doubles verify the PKCE challenge, return provider-specific identity fields, and simulate checkout and license issuance. Browser checks cover account separation, logout, history sync, entitlement restoration, backup encryption, cancellation and HTTP/3 races. Actual provider consent, real payments and WAN capacity require separate verification.

The release candidate contains the web assets, referenced wasm-bindgen snippets, the native race server for the build host and a checksum file. It excludes staging values, provider doubles, local state, credentials and test clients. The blog builder accepts the verified web directory via KAYBER_DIST. Production Worker bindings, identities, secrets and deployment remain separate. Run staging-check again after any change. For a local encrypted load test see [audience race tests](../rooms/README.md).

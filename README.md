# Kayber (`keybr-rs`)

Kayber is an independent Rust typing trainer for native desktop and WebAssembly. It uses adaptive lessons and renders 3D keyboards with OpenGL or WebGL2.

**The Linux, macOS and Windows clients are free and have no display ads.** No subscription is needed to practise on your own machine. Lessons, keyboard rendering and progress tracking run locally. Display ad support is compiled only for the web version and is off by default.

[Race online](https://www.alexpruteanu.cloud/kayber/#race) or choose **Race** in the navigation. Create a private room, copy the invitation and start when everyone has joined. See [room setup and load testing](rooms/README.md).

Analytics shows all-time and daily performance, a keyboard map of attempts and misses, and a separate 3D confidence view. Guests and desktop users keep progress locally. There is no global leaderboard.

[Sign in on the web](https://www.alexpruteanu.cloud/kayber/#account) with Google, GitHub or a passkey for free lesson history sync. Choose **Import guest history** on the original browser, then use the same sign-in method on each device. Different providers create separate accounts. Settings stay local. Use **Backups** in the footer to download or restore a JSON copy. Keep the file private. See [account setup and limits](accounts/README.md) and [privacy](https://www.alexpruteanu.cloud/kayber/privacy/).

## Practice and support

- In **Practice** click the keyboard name to open the showroom. Drag to rotate and use **Compare** for two layouts at the same scale. Switch sounds are synthesized. Choose **Settings → Keyboard and colors** for the Porcelain, Tidepool and Cinder sets.
- Under **Practice → Config → Lessons → Code**, choose Rust, Go, Python, TypeScript, C, SQL, JSON, Kubernetes YAML, Terraform, Bash or Vim notation. Paste while the panel is open or drop up to 32 ASCII source files, 256 KiB total. Whitespace is normalized. Clear the source or change lesson mode to discard it. Source and local drill results stay out of saved history. Vim exercises teach notation and do not execute commands.
- **Analytics → What to practice** can suggest a single-key drill. A local beta-binomial estimate ranks keys by lessons with at least one miss out of their last ten observations. The suggestion requires four lessons containing that key and misses in at least two.
- Web race hosts can [run a series and capture the leaderboard in OBS](rooms/README.md#streaming-a-private-series).
- [Support Kayber](https://www.alexpruteanu.cloud/kayber/#support) offers Pro for $2.99 per month or $24 per year, lifetime access for $39, or the web color pack alone for $4. Pro and lifetime include manual encrypted browser backups. Sign in before checkout for cross-device access. Use **Restore a purchase** to link a receipt key once. Guest unlocks last one session. Desktop builds include both sets free. See [billing and backup setup](support/README.md).

## Desktop downloads

[Download the latest Kayber release](https://github.com/xander1421/kayber/releases/latest) and choose the file for your platform. Each release includes checksums and license notices.

| Platform | File | How to run |
| --- | --- | --- |
| Linux x86-64 | `Kayber-x86_64.AppImage` | Run `chmod +x Kayber-x86_64.AppImage` then `./Kayber-x86_64.AppImage`. |
| Windows x64 | `Kayber-Windows-x64.exe` | Run the standalone executable. |
| macOS on Apple Silicon | `Kayber-arm64.dmg` | Open the disk image and drag Kayber to Applications. |

The Windows build is unsigned. The macOS build is ad-hoc signed and has no Apple notarization. Your OS may block these downloads. You can also build locally or [play in a browser](https://www.alexpruteanu.cloud/kayber/).

## Quick start

Install a current stable Rust toolchain with rustup. On Linux the desktop build needs a C toolchain, pkg-config and the ALSA and D-Bus development libraries. The web build uses Make and Python 3 for local serving.

```sh
git clone https://github.com/xander1421/kayber.git
cd kayber
cargo test --locked --workspace
cargo run --locked --release -p keybr-app
```

For a browser build, run `make setup` once and then `make serve`. Open [localhost](http://127.0.0.1:8080). Practice runs locally. Online races need a room server. See the [room protocols and limits](rooms/README.md) before hosting your own instance. The Rust crates and desktop executable retain their original internal names.

## How it works

The desktop and browser clients share a Rust engine. The 3D view draws the keyboard with OpenGL or WebGL2. Lesson selection uses recent timing and accuracy for each letter. Desktop keyboard detection depends on the operating system. Browser users can choose their layout manually.

## Keyboard navigation

Tab and Shift+Tab move the focus outline. Use arrows to move between controls, then Enter or Space to activate one. Esc closes an open panel or returns to typing. Ctrl+R restarts the lesson, race or test while typing. On macOS use Command+R.

Page Up and Page Down scroll by a screen with a few lines of overlap. Home and End jump to the top and bottom. With no control focused, Up and Down scroll smaller steps. Text fields keep their editing shortcuts. The desktop app uses AccessKit for screen readers.

## Automatic keyboard detection

Open **Practice** and select the keyboard name to see **Auto-detect keyboard**. The app checks connected keyboard names at startup and every three seconds. It matches 14 available 3D decks, including MacBook Pro, Keychron and HyperX Alloy Origins Core, by product name. Selecting a deck manually turns detection off. Turn it back on to resume matching. Your saved deck remains the fallback when detection cannot choose one.

- Linux reads kernel input device metadata for USB and Bluetooth keyboards. With multiple recognized models and readable input devices, the Linux app checks which keyboard has a key down when you type in a focused lesson, test or race. If both boards have keys down or a tap has already ended, the current deck stays visible. Windows and macOS use HID product names.
- On supported MacBooks the native app starts with the MacBook Pro deck. With one recognized external keyboard it follows the built-in keyboard and standard external ANSI, ISO or JIS types. Choose **Built-in** in Practice to keep the laptop deck visible. Unknown event types leave the current deck unchanged. It checks the keyboard type on local AppKit events. It needs no global Input Monitoring permission. Two keyboards reporting the same type cannot be distinguished. Select a deck manually when multiple external models match.
- On the web, use **Choose HID device** to share a compatible device in browsers supporting [WebHID](https://developer.chrome.com/docs/capabilities/hid). Automatic checks see only previously shared devices. Browsers may hide standard keyboard interfaces. Manual selection works without WebHID.
- Detection changes the visualization only. It does not change the typing layout, pair devices, capture input reports or modify firmware. Linux Studio refreshes its list every five seconds while open and disconnected. Keyboards without a detected Studio interface appear as **Typing only**, even if their exact 3D model is unavailable. Choose **Connect** on a Studio device to start an editing session.

### Keychron layouts

[Shop Keychron](https://www.keychron.com/?ref=kayber) — I may earn a commission on purchases through this link. The same optional link appears in the keyboard picker and keyboard settings on all platforms. Only clicking the link opens the store. No purchase is needed to use any layout.

New profiles start with the Keychron K2. A detected keyboard takes priority when auto-detection is enabled. Open the keyboard picker in Practice to preview each layout and pin a manual choice.

Select the deck name in Practice to switch manually. All four ANSI layouts are available immediately.

| Model | Layout | Keys |
| --- | --- | ---: |
| K2 | 75% | 84 |
| K6 | 65% with a compact navigation column | 68 |
| K8 | Tenkeyless with a separate navigation block | 87 |
| K10 | Full-size with a number pad | 104 |

These are independent visualizations. ISO, JIS and variants with extra keys such as the K10 Pro have different geometry. Automatic detection relies on the product name reported by the device and cannot always distinguish variants. In the browser, Kayber uses physical key codes to distinguish the K10 number pad from the top row. Desktop input can merge these keys. Keyboard firmware may handle lighting and Fn keys without sending a key event.

## Guided practice and the word corpus

**Mastery WPM** sets a fixed per-letter goal. **Auto pace** tracks 110% of median key speed for practice. With **Recover slow keys** enabled, each active letter must meet the mastery goal at its current smoothed speed. Turning recovery off uses each letter’s best speed. Both settings check accuracy over the last five samples for that letter.

| Path | Speed | Recent accuracy | Minimum evidence |
| --- | --- | --- | --- |
| Standard | Mastery WPM | 92% | 20 hits across at least 3 bursts |
| Fast start | 112% of Mastery WPM | 94% | 15 hits in at least 1 burst |

The default English sequence starts with **T E H A O N**. These letters allow 45 dictionary words. Adding **R** brings the pool to 98. Guided practice with **Real words** filters the full dictionary to active letters and any explicit drill letters. It favors words containing the focus letter and slow letter pairs, mixes in older letters, and retries missed words. With a review letter available, a normal burst targets 60% focus, 25% review and 15% unrestricted practice within the active alphabet. A new focus starts at 42%. If no real words match the focus, practice can use other unlocked words.

### Offline generation

Turn off **Real words** in Guided practice or select **Phonetic** in Typing Test to generate new letter sequences. The Rust model learns how often each character follows the previous two, including word boundaries. It trains locally on the embedded vocabulary. Generated words can be invented and can repeat. No model download or server is needed.

For Guided practice the engine prepares weighted prefixes once per lesson and reuses token buffers. Dictionary mode scores each allowed word once and samples from cumulative weights. Run `make bench-model` to measure training and 2,000 seeded lessons per mode at six keys and the full English alphabet. Throughput counts output characters including spaces.

### Neural sentence generation

Select **Practice → Config → Lessons → Sentences (EN)** or **Test → Sentences (EN)**. Practice uses the full English alphabet and finishes the last sentence at or above the target character count. Adjust **Capitals** and **Punctuation** under **Typing and focus**. Test mode keeps the selected word count exact. Its punctuation switch also capitalizes sentence starts. Numbers appear as quantities.

[The Rust trainer](crates/keybr-engine/build.rs) reads [sentences.txt](crates/keybr-engine/sentences.txt) at build time. Each line contains a plural subject, a present-tense verb, an adjective and a plural object, all lowercase English words. Save edits and rebuild to retrain. No typing history is used in training.

The model combines two 16-dimensional word embeddings in a hidden layer. It predicts a verb from the subject, then scores objects using both subject and verb. [The decoder](crates/keybr-engine/src/sentences.rs) limits choices to learned grammatical roles, adds modifiers and time phrases, and avoids recent subjects. It produces short independent sentences within a fixed vocabulary. Phrases can recur and some combinations may sound unusual. Run `make bench-model` for a sample and generation timings.

### Adding words

For English practice, add unique lowercase words to [practice-words.txt](crates/keybr-engine/practice-words.txt) and rebuild. These words expand the practice dictionary without changing letter unlock order. The original training lists live in [corpus.rs](crates/keybr-engine/src/corpus.rs). Rust embeds the lists in the binary. At startup, [build_model_for_language](crates/keybr-engine/src/lib.rs) filters for the layout and gives earlier entries more weight when training the letter model. Reordering entries can change the unlock sequence. [lesson.rs](crates/keybr-engine/src/lesson.rs) samples practice words at runtime. Guided practice remembers up to 128 recently generated words during the session. A targeted drill, a missed word, an explicit repeat setting or a small pool can still produce repeats. Test → Words shuffles the full available dictionary. Practice → Config → Word List has a Word pool slider. Books reads consecutive words from a separate excerpt, and Custom uses pasted text.

Run `cargo test --locked -p keybr-engine lesson::tests` after corpus edits to check progression and dictionary coverage.

## Arch Linux

From the checkout, run `make arch` to build a local package or `make update` to build, test and install it with pacman. The package name is `keybr-rs-git`.

## Build desktop and web

Both versions use the same Rust app and typing engine. The browser runs WebAssembly and saves progress in browser storage, separate from desktop. Live ZMK Studio over Bluetooth or USB requires the Linux desktop app.

Install the web tools once. Keep the CLI version in sync with `wasm-bindgen` in `Cargo.lock`.

```bash
make setup
```

Run from the repository root with Make installed.

```bash
make build      # Arch Linux only. Build, test and install or upgrade keybr-rs-git via pacman
make arch       # Arch Linux package only, saved under target/arch/
make rebuild    # Build desktop and web for release
make native     # Build only target/release/keybr-rs
make web        # Compile Rust to WebAssembly and generate dist/
make serve      # Build web and serve http://127.0.0.1:8080 with Python 3
make staging    # Local Workers, staging SSO, HTTP/3 races and simulated payments at http://localhost:18793/kayber/
make staging-check  # Disposable browser, billing and race checks
make promote        # Package verified local artifacts without deploying
```

For local staging, install Wrangler and run `npm ci --prefix accounts`, `npm ci --prefix support` and `npm ci --prefix staging` once. See [staging checks](staging/README.md).

Use `make serve PORT=8081` to change ports. After Rust edits, run `make web` in another terminal and refresh the page. To deploy, publish the contents of `dist/` together on a static HTTP server that serves `.wasm` as `application/wasm`.

## Package the desktop app

With Rust, Make and the platform build tools installed, `make package` builds the package for the current host. The scripts use `target/` unless `CARGO_TARGET_DIR` is set. Web setup is independent.

- **Linux x86-64** — `make appimage` creates `target/Kayber-x86_64.AppImage`. Install the ALSA and D-Bus development packages, pkg-config, curl, coreutils and librsvg (`rsvg-convert`). First build downloads appimagetool and the AppImage runtime and verifies their SHA-256 hashes. The image uses system glibc, ALSA, D-Bus and graphics drivers. Build on the oldest distribution you intend to support.
- **Windows x64** — Run `rustup target add x86_64-pc-windows-msvc` once. On Windows use the MSVC build tools and Windows SDK. For cross-compilation on Linux install `cargo-xwin` and LLVM with Clang and LLD. Run `make windows` to generate `target/x86_64-pc-windows-msvc/release/keybr-rs.exe`. The executable uses a static C runtime. The manual **Windows x64** workflow runs tests on a Windows runner and archives the executable. Live ZMK Studio is Linux-only.
- **macOS** — Install Xcode Command Line Tools and run `brew install librsvg`. Then `make mac` packages the host architecture in `target/Kayber-<architecture>.dmg`. Open the disk image and drag Kayber to Applications. The app is ad hoc signed for local use. Public distribution requires Developer ID signing and notarization. The manual **macOS disk image** GitHub Actions workflow builds, verifies and archives a DMG on a Mac runner.

## Run Tests

```bash
cargo test --workspace
```


## Licenses

Kayber source is [MIT licensed](LICENSE). The bundled [Geist](crates/keybr-app/assets/fonts/Geist-OFL.txt) and [JetBrains Mono](crates/keybr-app/assets/fonts/JetBrainsMono-OFL.txt) fonts have their own SIL Open Font Licenses.

### Publishing a desktop release

A version tag such as `v0.1.2` triggers the desktop release workflow. Match the workspace version in Cargo.toml and include `packaging/releases/v0.1.2.md` for that version before tagging. The publish job runs after all three platforms pass tests and packaging. It attaches the builds, license notices and checksums to the GitHub release.

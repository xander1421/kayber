# KEYBR // 2077 (`keybr-rs`)

Cleanroom Rust adaptive touch-typing trainer porting the full **keybr.com** engine to a **zero-browser, pure-Rust native binary** (OpenGL 3.3 / embedded OpenGL ES 3.0) and **WebAssembly** (`WebGL2`), powered by a real-time 3D GPU beveled polyhedral cyberdeck mesh engine.

## Zero-Overhead Native & Embedded Design

- **Zero Chrome / Electron / WebKit / GTK** on desktop: links strictly to `libc`, `libm`, and `libgcc_s` (`~7.0 MB` stripped release binary, `~1.76 MB` gzipped WASM).
- **Real 3D GPU Polyhedral Mesh Pipeline** (`crates/keybr-app/src/cyber_mesh_3d.rs`): procedurally builds watertight 3D sculpted mechanical keycaps (concave spherical dish, 4-way chamfer bevels, tapered skirts, glowing polycarbonate diffuser collars) and a chamfered brushed-titanium cyberdeck enclosure, rendered in **one GPU draw call** with a real 24-bit Z-buffer, Blinn-Phong specular + Fresnel neon rim lighting, and real-time dynamic 3D point lights.
- **Desktop + Embedded ARM/GLES 3.0 + WebGL2**: automatically selects GLSL `330 core` on desktop OpenGL and GLSL `300 es` on embedded OpenGL ES 3.0 (Raspberry Pi, Linux handhelds/SBCs) and WebGL2 browsers.
- **Lowest Latency Input**: captures raw `Event::Text` / `Event::Key` events at the top of each frame with monotonic microsecond timestamps before UI layout, zero event allocations on idle frames, and zero MSAA resolve lag.

## Engine & Features (`crates/keybr-engine`)

- Order-3 Phonetic Markov chain word generator trained from a cleanroom English lexicon with weak-key prefix indexing and compact `.kpm` binary codec.
- Per-key EMA latency smoothing (`alpha = 0.1`), target speed confidence (`target_ms / filtered_ms`), progressive letter unlocking (starts at 6 keys), and weakest-key focus targeting.
- Polynomial least-squares learning-rate regression (degrees 1–3, latest contiguous session, `R² >= 0.5`) forecasting remaining lessons to target WPM.
- Strict stop-on-error, forgiving 3-char lookahead recovery (replaced & skipped characters), space-skips-words, and confusion matrix tracking.
- All 6 lesson modes: **Guided**, **Word List**, **Books** (public-domain excerpts), **Custom Text**, **Code** (Rust/TypeScript/Python/C/SQL/JSON), and **Numbers** (Benford's law).
- 8 physical layouts (**QWERTY US/UK, Dvorak, Colemak, Colemak-DH, Workman, AZERTY FR, QWERTZ DE**) with unigram/bigram ergonomic comparison (home/top/bottom row, hand alternation, finger switches, SFB, travel distance).
- All 8 pages: **Practice**, **Profile**, **Typing Test**, **Layouts**, **Cyber-Race** (local AI bots + Ghost Replay), **High Scores**, **Help**, and **Account & Ads** (JSON + `.kbr` binary export/import, 6 themes, 3D FX controls, and configurable keybr.com-matching `970×90` + `160×600` web ad slots).

## Install on Arch Linux (AUR / `makepkg`)

```bash
git clone https://github.com/xander1421/keybr-rs.git
cd keybr-rs/packaging/arch
makepkg -si
```

Installs `/usr/bin/keybr-rs`, desktop launcher (`/usr/share/applications/keybr-rs.desktop`), and SVG icon (`/usr/share/icons/hicolor/scalable/apps/keybr-rs.svg`).

## Run Native Desktop from Source

```bash
cargo run --release -p keybr-app
```

## Build & Serve WebAssembly Locally

Requires `wasm32-unknown-unknown` target and `wasm-bindgen-cli`:

```bash
./web/build-web.sh
python3 -m http.server 8080 --directory dist
# Open http://127.0.0.1:8080
```

## Run Tests

```bash
cargo test --workspace
```

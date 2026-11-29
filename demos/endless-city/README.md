# Endless City

[Play in a WebGPU browser](https://endless-city-port.pages.dev/)

Rust port of NVIDIA’s 2010 GeForce GTX 580 demo. The native and browser players share the city generator and wgpu renderer. They load the original grammar, mesh parts, textures, displacement maps, skyboxes, and audio from the installer. [Original NVIDIA release](https://www.nvidia.com/en-us/geforce/community/demos/)

## Native and web

Install Rust 1.92 or later, Python with Pillow, and an NSIS archive extractor such as `unar`. Extract `SetupEndlessCity.exe` and point the content script at the directory containing `EndlessCity.npk`.

```sh
unar -o original SetupEndlessCity.exe
python3 scripts/content.py original/SetupEndlessCity data
scripts/dev.sh run
```

Prepare the content again when upgrading an older checkout. On GPUs with BC texture compression, the port uses the original 2048×2048 normal maps and 1024×1024 displacement maps with their full mip chains. WebGPU starts at the authored 256×256 mip level and loads the larger levels after the first frame. Devices without BC support use decoded 256×256 textures.

For a web build, install the Wasm target and build the static site.

```sh
rustup target add wasm32-unknown-unknown
scripts/dev.sh web
python3 -m http.server --directory dist 8080
```

`scripts/deploy-cloudflare.sh` publishes the browser build and the prepared content with Wrangler. Its optional argument selects a Pages project. Build output and original content are ignored by Git.

## Controls

| Input | Action |
| --- | --- |
| F1 / F2 / F3 | Orbit / flight / autopilot |
| Mouse | Click and drag to look in the browser. Click to capture the mouse in the native flight window. |
| W A S D / Space / X or C | Move / ascend / descend |
| 1 / 2 / 3 | Standard / split / white shading |
| 6 | Wireframe |
| 7 / 9 | Tessellation off / on |
| H / J | Headlight / daylight |
| P | Show or hide FPS, frame time, scene triangles, and active lights |
| 0 | Reset rendering modes |
| M / F11 | Native sound and fullscreen |

Run `scripts/dev.sh shot 0` to save a reproducible native frame without the performance overlay. Pass `--keys 2,6` to the executable’s `--shot` mode to capture split shading and wireframe. The browser requires a click to start audio.

```sh
scripts/dev.sh check
cargo test --locked
cargo test --locked expands_the_shipped_city_repeatably -- --ignored --nocapture
```

[Engine and parity notes](docs/ENGINE.md)

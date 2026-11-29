# G-SYNC Pendulum

[Play in a WebGPU browser](https://gsync-pendulum-port.pages.dev/)

Rust and wgpu port of NVIDIA’s 2013 display demo. The native and web players share the renderer, using the original terrain, gazebo, brass pendulum, and environment map. Compare fixed refresh, unsynchronized scanout, and variable refresh at different source frame rates. [Original NVIDIA release](https://www.nvidia.com/en-us/geforce/community/demos/)

## Build and run

Install Rust 1.92 or later, Python with Pillow, and an NSIS extractor such as `unar`. Download NVIDIA’s [1.13 installer](https://us.download.nvidia.com/downloads/cool_stuff/demos/Setup_G-SYNC_1.13.exe), extract it, and point the converter to the extracted `demo.npk`.

```sh
unar -o original Setup_G-SYNC_1.13.exe
python3 scripts/content.py "$(find original -name demo.npk -print -quit)" data
scripts/dev.sh run
```

For a browser build, install the Wasm target. Serve the generated site from localhost or HTTPS.

```sh
rustup target add wasm32-unknown-unknown
scripts/dev.sh web
python3 -m http.server --directory dist 8080
```

`scripts/deploy-cloudflare.sh` builds the static site and publishes it with the two prepared content files. The original installer, prepared data, and deployment files are Git-ignored.

## Native controls

| Input | Action |
| --- | --- |
| 1 / 2 / 3 | No VSync / VSync / variable refresh simulation |
| 4 / 5 / 6 / 7 / 8 | 40 / 50 / 60 / 40–60 / 35–50 fps presets |
| F / O | Focus on pendulum / orbit camera |
| [ / ] | Decrease / increase camera spin speed |
| Drag / M then scroll | Move the camera / enable zoom |
| 0 / Space | Toggle the sign / reset swing and test bar |
| T / S | Test pattern / supersampling |
| F11 / Esc | Fullscreen / leave fullscreen or quit |

Use `scripts/dev.sh run --fps MIN:MAX` for a custom native starting range. The browser has the same scene controls plus live frame-rate sliders. `scripts/dev.sh shot 2.75` saves a deterministic native capture, and `scripts/dev.sh check` runs code and timing checks.

Both builds simulate the display modes. The original Windows demo can engage NVIDIA G-SYNC through the graphics driver. This port illustrates the timing differences on your existing display. [Rendering and parity notes](docs/ENGINE.md)

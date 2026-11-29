# Development

`scripts/dev.sh` has every task; run it without arguments for the list. Nothing opens a
window except `run` and `open`. `webtest` drives the browser version in headless Chrome
(WebGPU only: the demo needs compute and storage buffers) and fails on WebGPU validation
warnings.

    scripts/dev.sh shot PRESET FRAMES [out.png]   a preset (or "random") after FRAMES

`examples/shot.rs` also takes `SEED=ms` (the clock seed), `AUTO=1` (autopilot) and
`KEYS=c@200,w@400` (keys pressed at frames).

- `demo.rs` runs a frame; `state.rs` holds the timing, autopilot and input; `slices.rs`,
  `rock.rs` and `field.rs` build the rock; `water.rs` the waterfalls; `fly.rs` and
  `bugs.rs` the dragonflies; `listen.rs` the water's loudness; `render.rs` the passes.
- `data.rs` finds the demo's files, loose or packed (split for the 25 MiB Pages limit);
  `image.rs` reads DDS (DXT1/5, A8L8) and TGA; `nma.rs` the text scenes; `preset.rs`
  the presets.
- `player.rs`, `native.rs` and `web.rs` run it in a window and in a page.

Deployment: `scripts/deploy-cloudflare.sh` builds, packs and uploads to Cloudflare Pages
(`cascades-port`) with the demo's files. It is not connected to Git.

## Unpacking the original

`nzd_CascadesSetup_1.2.exe` (NSIS) unpacks with `unar`; the folder inside it is the demo
folder (`bin/cascades.exe`, sha256 `14e9dedabb1195fc…`). Set `CASCADES_DATA` to it or
link it as `data/`, then `sh scripts/dev.sh all`.

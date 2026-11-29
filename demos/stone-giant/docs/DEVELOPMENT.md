# Development

`scripts/dev.sh` has every task; run it without arguments for the list. Nothing opens a
window except `run` and `open`. `webtest` drives the browser version in headless Chrome
(WebGPU: the demo needs compute and storage buffers) through the loading screens to the
idle view and into the benchmark, and fails on WebGPU validation warnings.

    scripts/dev.sh shot SECONDS [out.png]     the demo SECONDS in (Enter at 31 s)

`examples/run.rs` steps the demo at a fixed rate without a window:
`--shot T out.png`, `--enter T`, `--key T F1|F2|F4|P|O|Space`, `--fps N`, `--size WxH`.
The loading screens take about 27 s at 60 steps a second. `examples/wgsl.rs NAME`
prints a shader's translated WGSL; `tools/cmp.py` compares a capture of the original
with a port frame.

- `game.rs` is the scripts; `anim.rs`, `camanim.rs`, `particles.rs` and `physics.rs`
  are the engine pieces they use; `scene.rs` loads units with their meshes, materials
  and animations; `render/` is the renderer, `shader/` the DXBC translator.
- `player.rs` runs a frame and tracks the sounds; `native.rs` and `web.rs` are the
  window and the page.

Deployment: `scripts/deploy-cloudflare.sh` builds, packs and uploads to Cloudflare Pages
(`stone-giant-port`) with the demo's resources in 28 parts. It is not connected to Git.

## Unpacking the original

`StoneGiant-Setup.exe` (Inno Setup, sha256 `527f372a5df173e6…`) unpacks with
`innoextract`; `app/` inside it is the demo folder (`bundle/`, `exe/stone_giant.exe`).
Set `STONE_GIANT_DATA` to it or link it as `data/`, then `sh scripts/dev.sh all`.

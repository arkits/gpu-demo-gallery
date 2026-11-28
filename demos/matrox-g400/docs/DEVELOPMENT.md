# Development

`scripts/dev.sh` has every task; run it without arguments for the list. Nothing opens a
window except `run` and `open`. `compare` draws several moments natively, in WebGPU and in
WebGL2 and compares the pixels.

- `src/dk.rs` reads the Softimage tinyFiles, `src/dsc.rs` the scene description,
  `src/image.rs` the pictures, `src/data.rs` the folder, the PDI archive or a pack.
- `src/scene.rs` builds and animates the scene, `src/render.rs` transforms, lights and draws
  models as the exe does, `src/particles.rs` the particle systems, `src/tex.rs` the 16-bit
  textures, `src/menu.rs` the menu, `src/demo.rs` the program and the effects.
- `src/d3d.rs` is the Direct3D 6-8 pipeline on wgpu shared with the other ports of this batch.
- `examples/`: `shot` and `frames` render moments (keys `menu`, `credits`), `probe` reads
  every file, `scene` prints the scene and its animation.

Deployment: `scripts/deploy-cloudflare.sh` uploads to Cloudflare Pages with the demo's files
packed with xz (`local/assets.json` lists the parts) and the music as FLAC.

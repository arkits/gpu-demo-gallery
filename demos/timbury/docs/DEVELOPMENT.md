# Development

`scripts/dev.sh` lists the commands. Run `all` with the original data to lint native and
WASM builds, verify asset parsing, render in a hidden native window and run Chrome
tests for WebGPU and WebGL2. The comparison checks five frozen frames from each browser
backend against native frames.

`?time=15&yaw=0.4&pitch=-0.1&key=2` shows a frozen moment. Use the same values with
`scripts/dev.sh shot` to save a native frame (key `1` or `-` is the movie as cut, `2` the
free camera taken over from it, `f` the free camera around the head). The shot draws the moment 60 times so the
measured exposure settles (`TIMBURY_FRAMES=1` shows the first frame only);
`TIMBURY_LENS=lens.png` also saves the lens picture (`glassLenses_f_sceneTex`), and
`TIMBURY_ZOOM=n` moves the free camera in by e^n for close-ups, e.g.
`TIMBURY_ZOOM=1.6 scripts/dev.sh shot 25 3.14 0 f face.png` for the lenses.
`cargo run --release --example dump -- DATA models/test.nmb renderPasses` prints any
part of a scene file as a tree.
`TIMBURY_ONLY=part` (native only) draws just the shapes whose names contain
`part`, to find which shape makes a stray picture. `cargo run --release
--example probe -- DATA PART [SECONDS...]` prints where Timbury's main-pass
shapes containing PART land at those moments; `PROBE_NODES=a,b` adds
transforms, `PROBE_KEYS=node` prints a node's key changes, `PROBE_HEAD`,
`PROBE_TANGENT` and `PROBE_SWARM` check the head box, tangent convention and
swarm parts.

`scripts/deploy-cloudflare.sh --prepare` stages the web build and lossless assets in
`dist/cloudflare`. Assets larger than 24 MiB are split into numbered parts, and audio
is compressed to FLAC. Git ignores the original files and generated output.

The demo data is git-ignored and linked in: `data/{models,textures,ui,audio}` are
symlinks to the unpacked original. Tests need `TIMBURY_DATA=$PWD/data` (which
`dev.sh` sets); `scripts/pack.sh` follows the symlinks with `find -L`.

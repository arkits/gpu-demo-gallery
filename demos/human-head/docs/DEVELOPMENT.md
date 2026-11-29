# Development

`scripts/dev.sh` lists the commands. With the demo in `data/` and `data/asm/` compiled:

```sh
sh scripts/dev.sh check                  # fmt, clippy (native and wasm), tests
sh scripts/dev.sh shot 0 0 out.png [VIEW] # preset 1 at 0 s; VIEW 1–5 shows an irradiance texture
sh scripts/dev.sh web                    # the site in dist/cloudflare (no upload)
sh scripts/dev.sh webtest webgpu         # headless Chrome: start, menus, presets, keys, drag
sh scripts/dev.sh all
```

`?time=SECONDS&preset=N&key=K` on the page draws one moment (the original's frames stepped 30
a second) and stops, for comparing with native shots.

Tests: `crates/nv-scene/tests` read both scene files to their last byte and the menu scene;
`crates/gp4/tests` translate all 29 listings and validate the WGSL with naga;
`crates/human-head/tests/decoded.rs` pins values taken by running HumanHead.exe's own code
(waxiness, the cube cross, rand).

## Reproducing the reverse engineering

```sh
unar -o x NVIDIA-demos/nzd_HumanHeadSetup.exe        # x/nzd_HumanHeadSetup/{bin,models,...}
GHIDRA_INSTALL_DIR=/opt/homebrew/opt/ghidra/libexec \
JAVA_HOME=/opt/homebrew/opt/openjdk@25/libexec/openjdk.jdk/Contents/Home \
  npx -y rea-agents@6.10.1 decompile-all bin/HumanHead.exe --output full --provider ghidra
```

The schema came from the registration code (pattern in `tools/schema_rs.py`'s docstring) and a
type fit against the two scene files.

## Deploying

`sh scripts/deploy-cloudflare.sh` builds the web player, packs what the demo reads
(`examples/pack.rs` records the reads; xz, split at 24 MiB by `scripts/pack_parts.py`, manifest
`assets.json`), adds `background.mp3`, and uploads to the `human-head-port` Pages project. Git
ignores the demo's files and every build output.

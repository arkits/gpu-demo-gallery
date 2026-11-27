# Development

`scripts/dev.sh` lists the commands. Run `all` with the original data to lint native and
WASM builds, verify asset parsing, render in a hidden native window and run Chrome
tests for WebGPU and WebGL2. The comparison checks four frozen frames from each browser
backend against native frames; both must match at `--max-mean 1.5`.

`?time=5&yaw=0.4&pitch=-0.1&key=w` shows a frozen moment (keys are typed in order). Use the same values with
`scripts/dev.sh shot` to save a native frame.

`scripts/deploy-cloudflare.sh --prepare` stages the web build and lossless assets in
`dist/cloudflare`. Assets larger than 24 MiB are split into numbered parts, and audio
is compressed to FLAC. Git ignores the original files and generated output.

## Original data

The installer `Ogre_1.1.exe`
(sha256 `e5532c43eb93dcd607c24445568b99b4575a8938ce6f7c4b0d13132531f4c054`)
is an InstallShield setup. Unpack it (the `.exe` itself is never run) and point
`OGRE_DATA` at the extracted `files/` directory, which holds `models/`,
`textures/`, `shaders/`, `audio/` and `bin/args.txt`:

```sh
# one way to unpack: unshield the cabinets, then the InstallShield archives
unshield x data1.cab -d unpacked
python3 unpack.py unpacked
OGRE_DATA=/path/to/files scripts/dev.sh check
```

`bin/Spellcraft.exe`
(sha256 `902a9634ef8cb8a4dfc55075139a0d6099c27afe9b625009813ad0ef3a767f81`)
was analyzed statically only: `rea inspect` plus `rea decompile-all`
(2351 functions) with Ghidra, `JAVA_HOME=/opt/homebrew/opt/openjdk@25`
and `GHIDRA_INSTALL_DIR=/opt/homebrew/opt/ghidra/libexec`. Kind names and
field layouts in `src/tree.rs` (`NVMatrixTransform`, `NVSubdivisionIFS`,
`NVGeometryKeyframe`/`NVGeometryChannel`, `NVRenderPass`, `NVLightParam`)
were recovered from the decompilation; `[I]` in `docs/ENGINE.md` marks
what was inferred rather than read.

Nine `.nmb` files merge into one performance (`args.txt`, `NVDemoTest:
Merging scene`): `boss_scene_nv31.nmb`, `boss_subd_anim_occlusion.nmb`,
`boss_vest_subd_anim.nmb`, `boss_anims.nmb`, `creepA_anim_h.nmb`,
`creepB_anim_h.nmb`, `creep_Bx_anim_h.nmb`, `creepC_anim_h.nmb`,
`creepCx_anim_h.nmb`. `src/tree.rs` reads each to the last byte
(`tests/data.rs: scenes_parse_strictly_and_round_trip`).

## Coverage

- `tests/data.rs`: strict parsing and packing, 21 shapes with geometry and
  transforms, menu textures present, 19 shadow casters, 17 channels about
  40 s long, creep and string keys starting at 8 s and 38.8 s, finite samples.
- Unit tests: MaxTransform composition, key search, Catmull-Clark steps,
  the orbit's limits, the starting camera and light, creep turns.
- `dev.sh smoke`: offscreen frames in a hidden window.
- `dev.sh compare`: native against WebGPU and WebGL2 on four stills, mean
  at most 1.5 (alpha writes are masked so the canvas stays opaque).

## Deploy

Live at <https://ogre-port.pages.dev> (`scripts/deploy-cloudflare.sh`,
project `ogre-port`). Only the built page, the packed assets and the FLAC
audio are uploaded.

## Licence

The original models, textures, shaders and audio belong to NVIDIA; they stay
out of Git (see `.gitignore`). This port's code is part of
`gpu-demo-gallery`.

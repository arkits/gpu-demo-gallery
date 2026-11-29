# Human Head

A Rust and wgpu port of NVIDIA's **Human Head** demo for the GeForce 8800 Ultra (2007, OpenGL
and Cg). Eugene d'Eon's skin shader lights the actor Doug Jones' head in texture space, blurs
that light five times with a sum of Gaussians and mixes it back per colour channel, so light
bleeds through the skin as it does through real skin. The player reads the demo's own scene
files and runs its Cg programs, compiled by the demo's own Cg runtime for the GeForce 8800's
profile and translated from NV_gpu_program4 assembly to WGSL.

[Open the player](https://human-head-port.pages.dev/) (WebGPU, or WebGL2 where there is no WebGPU)

The page downloads the demo's files with it (packed losslessly, 71 MB). The files are NVIDIA's
and are not in this repository. For a local build, unpack `nzd_HumanHeadSetup.exe` (it is an NSIS
installer; `unar` opens it), link its folder (`bin`, `models`, `shaders`, `textures`,
`UserInterface`, `audio`) to `data/`, then compile its programs once with its own `cg.dll`, run
under Unicorn (`pip install unicorn pefile`):

```sh
python3 tools/hh_compile.py data data/asm   # the programs, as the viewer compiles them
cargo run --release -- data                 # native player
sh scripts/dev.sh shot 0 0 target/shot.png  # a frame of preset 1
sh scripts/dev.sh web                       # the site in dist/cloudflare
sh scripts/deploy-cloudflare.sh             # Cloudflare Pages, with the files
```

It plays as the original does. It starts on preset 1 and turns slowly; every minute it jumps to a
preset chosen by `rand() % 6`. The menus are the demo's: the six presets at the bottom left, and
Menu at the top left with Help, Mouse Control (what a drag moves: the camera, the head, light 1
or light 2), Shader FX (waxiness, ambient light, background, chrome amount and bumpiness) and
Quit. With the camera, a left drag turns, a right drag (or left and middle) moves in and out, a
middle drag pans; the head and lights turn with any button. Keys: `1`–`5` show the five blurred
irradiance textures, `0` the image again, `A` stops or starts the turning, `-` and `=` slow it
down and speed it up, `W` wireframe, `F1` help, Esc quit (native). The port adds `M` for mute and
`Enter` for full screen. The background music loops at full volume, as in the original.

How it was rebuilt is in [the engine notes](docs/ENGINE.md); how to check it, in
[development](docs/DEVELOPMENT.md).

## Differences

- The background: the viewer draws its sky cube at ±1 around the eye with the camera's near
  plane at 10, so OpenGL clips all of it and the original shows black. The port keeps that, which
  means the Background slider changes nothing here either. [I: from the geometry; the original
  could not be run for comparison.]
- The original adds 0.033 to its clocks once a frame; the port steps that 30 times a second
  [I: about the frame rate the demo had on the GeForce 8800 Ultra].
- Menus are laid out in CSS pixels (1/devicePixelRatio of a screen pixel), so they keep the size
  they had on the 1920 × 1200 screen the demo was made for.
- WebGL2 only: the shadow of light 2 comes out harder, with speckles, than in WebGPU and the
  native player (which agree). Light 1 matches.
- Not ported: the developer keys (F3, F10 slider panel, record and playback `c` `p`, slider files
  `[` `]`, `z` `y` `Z`, `r`, `e`, `t`, `v`, `H`).

Without a GeForce 8 the original does not run (it needs NV_gpu_program4), and Wine on macOS does
not provide it, so there are no reference frames; the port follows the code.

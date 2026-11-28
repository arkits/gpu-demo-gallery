# Ogre

A native and web port of NVIDIA's 2003 GeForce FX "Ogre" demo (Spellcraft) using Rust and wgpu.
An ogre boss dances while creeps join in, then climbs a rope: subdivision surfaces, bump
mapping, ambient occlusion and a shadow map from a movable light, with the original menu.

[Play Ogre](https://ogre-port.pages.dev/) · [Original download](https://www.nvidia.com/en-us/geforce/community/demos/)

Put the extracted original `models`, `textures`, `shaders` (only read for reference) and `audio`
directories in `data/`, or set `OGRE_DATA`. The original content belongs to NVIDIA.

```sh
scripts/dev.sh run       # native player
scripts/dev.sh web       # local web build
scripts/dev.sh all       # native, WebGPU and WebGL2 checks
scripts/dev.sh package   # macOS app and Windows executable
```

| Input | Does |
|---|---|
| Left drag | Turn (it keeps turning after you let go) |
| Right / middle drag | Zoom / pan; the wheel and pinching also zoom |
| Menu, top left | Display, navigation (camera or light) and controls, as in the original |
| Space, O, F (held) | Pause, slow motion, four times faster |
| A, W, M, R | Music, wireframe, sliders, reset |
| L, s, c, C | Move the light, look from it, back to the camera, fly camera |
| V | Picture fit: fill the window in true proportions (default), the original square view boxed, or stretched as the original did |
| Enter | Full screen |

See [engine notes](docs/ENGINE.md) and [development](docs/DEVELOPMENT.md).

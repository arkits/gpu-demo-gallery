# Cascades

A port of NVIDIA's "Cascades" demo for the GeForce 8800 (2008, Direct3D 10) to current
systems: browsers with WebGPU, macOS and Windows. Written in Rust with wgpu. A rock grows
on the GPU from layered noise, slice by slice, as the camera climbs it; waterfalls of
particles run down it, wet it as they go and throw mist and a rainbow; a flock of
dragonflies flies around it. It follows `cascades.exe` as decompiled: the slice scheduler,
the rock's random generator, the presets, lights and textures, the camera's autopilot,
the waterfalls, the dragonflies and the sound. It reads the demo's own scenes, presets,
pictures and sounds; the HLSL shaders are translated to WGSL, the geometry shaders as
compute.

Play it: https://cascades-port.pages.dev

The demo's files are NVIDIA's and are not in this repository. Put the contents of its
folder (the one with `bin`, `models`, `presets`, `shaders`, `textures`, `textures_BIG`,
`audio`) in `data/`, or point `CASCADES_DATA` at it.

    scripts/dev.sh run      native player
    scripts/dev.sh web      browser version at http://127.0.0.1:8080/
    scripts/dev.sh all      every check

| Input | Action |
|---|---|
| Drag | Turn; let go while moving and it keeps turning |
| Right drag, middle drag | Zoom, pan |
| Ctrl+click (Cmd+click on a Mac page) | Start a waterfall where you click on the rock |
| Enter | Autopilot on or off (it also starts after 45 idle seconds) |
| p | Back to the starting view |
| ↑ ↓ | Climb, descend |
| Space | Turn about a point near the camera |
| c | Follow a dragonfly |
| z | Clear the waterfalls |
| g, t, l | New rock, textures, lights |
| L | Turn the lights |
| r, 0-9 | A random preset, a numbered one |
| f | Freeze, slow motion, full speed |
| w | Wireframe |
| s | Slider panel: drag a slider to change the shading |
| b, P | Dragonflies on or off, as paper planes |
| h, F1, a | Help, about |
| m | Mute |
| F11 (native), Full screen button (page) | Full screen |

Not ported: saving presets (Shift+0-9) and the developer keys that write files or show
statistics. The slider labels use Liberation Sans Bold (SIL OFL, `assets/`), which has
Arial's metrics, in place of the Windows font. The vines are switched off in the demo's own
`args.txt` and are not ported either.

How the original works: [docs/ENGINE.md](docs/ENGINE.md). Building and checking:
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

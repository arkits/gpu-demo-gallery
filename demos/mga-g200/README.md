# Matrox MGA-G200 Tech Demo

A port of Matrox's MGA-G200 Tech Demo (1998, Direct3D 5, for the Millennium G200 and
Mystique G200) to current systems: browsers (WebGPU, or WebGL2), macOS and Windows. Written
in Rust with wgpu. A 50-second loop to the demo's music: a flight over a fogged coast with
moving caustics on the water and a light trailing sparks, up through four layers of cloud
to a spinning earth inside a blue shell, then a burst of 64 rays behind the wiping Matrox
logo and "Powered by".

The original was built on Jukka T.'s ALIBI engine: the program does its own scene graph,
3D Studio loading and keyframes, and its driver DLL (`Matrox.vd`) does its own transform,
lighting, clipping and projection before handing screen-space triangles to Direct3D. The
port does the same work in the same order, from the decompiled exe and DLL, and plays the
resulting Direct3D 5 render states back on wgpu.

Play it: https://mga-g200-port.pages.dev

The demo's files are Matrox's and are not in this repository. Put the demo's folder (the
one with `Matrox.dat`) in `data/`, or point the player at it. `Matrox.dat` is read as it is:
the port deciphers it as the original does.

    scripts/dev.sh run      native player
    scripts/dev.sh web      browser version at http://127.0.0.1:8080/
    scripts/dev.sh all      every check

| Input | Action |
|---|---|
| Space | Pause, play |
| m | Mute |
| Enter, Esc | Full screen, quit (native) |

How the original works and what the port reproduces: [docs/ENGINE.md](docs/ENGINE.md).

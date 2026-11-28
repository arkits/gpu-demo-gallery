# Matrox G400 Tech Demo

A port of the Matrox G400 Tech Demo (Digital Illusions for Matrox, 1999, Direct3D 6) to
current systems: browsers (WebGPU, or WebGL2), macOS and Windows. Written in Rust with wgpu.
The program's menu, then a two-minute flight after a fairy through a forest clearing at dusk:
a well, a log cabin with a smoking chimney, a waterfall feeding a stream, glowing
mushrooms, butterflies, and a stone table that reads *matrox*. The water reflects the scene
and ripples by environment-mapped bump mapping, the stone and the chest are bump mapped, the
fairy's flickering light colours the trees she passes, and the table casts stencil shadows.
Then the credits pictures, and back to the menu, to the demo's own music.

Everything comes from the installed demo: its PDI archive, the Softimage database (scene,
hierarchies, materials, textures, shapes, lights, camera, animation curves) and its pictures,
read and drawn as Matrox.exe does it, down to its CPU transform and lighting and 16-bit
textures. It was checked frame by frame against the original running under Wine.

Play it: https://matrox-g400-port.pages.dev

The demo's files are Matrox's and are not in this repository. Put the installed demo's
folder (with `data5.pdi`) in `data/`.

    scripts/dev.sh run      native player
    scripts/dev.sh web      browser version at http://127.0.0.1:8080/
    scripts/dev.sh all      every check

| Input | Action |
|---|---|
| Mouse | The menu: *start DEMO mode*, instructions, credits, the rally logo, exit |
| Esc | From the show back to the menu; from the menu, quit (native) |
| m | Mute |
| Enter | Full screen |

How the original works: [docs/ENGINE.md](docs/ENGINE.md).

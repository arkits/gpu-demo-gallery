# Stone Giant

A port of BitSquid and Fatshark's "Stone Giant" DirectX 11 tech demo (2010), shown at
the GeForce GTX 400 launch, to current systems: browsers with WebGPU, macOS and
Windows. Written in Rust with wgpu. A giant of stone and crystal stands in a cave; the
benchmark is a three-minute cinematic in which drones swarm out of the walls and the
giant smashes them with a hammer. Every rock and the giant are tessellated and
displaced on the GPU.

It reads the demo's own bundles (units, materials, animations, particle effects, the
camera animation, sounds, the compiled shader libraries and the render configuration)
and runs them the way the BitSquid engine in `stone_giant.exe` does: the DXBC shaders
(vertex, hull, domain and pixel) are translated to WGSL when they load; Direct3D 11's
fixed-function tessellator runs as a compute pass; the deferred renderer follows the
demo's `renderer` config layer by layer; the Lua game scripts are ported to Rust.

Play it: https://stone-giant-port.pages.dev

The demo's files are BitSquid's and Fatshark's and are not in this repository. Install
the demo (or unpack its installer with `innoextract`) and put the folder holding
`bundle/` in `data/`, or point `STONE_GIANT_DATA` at it.

    scripts/dev.sh run      native player
    scripts/dev.sh web      browser version at http://127.0.0.1:8080/
    scripts/dev.sh all      every check

| Input | Action |
|---|---|
| Mouse | Look around (idle view); click the page first in a browser |
| W A S D, Q E | Fly; down, up |
| Wheel | Flying speed |
| Space | Mouse look on or off |
| Enter | Start the benchmark; Enter again stops it |
| F1 | Wireframe (native only: WebGPU has no line rasterization) |
| F2 | Tessellation on or off |
| F4 | Frame rate and benchmark averages |
| M | Mute |
| F11 (native), Full screen button (page) | Full screen |
| Esc (native) | Quit |

Run the native player with `scripts/dev.sh run -debug` to enable the benchmark debug controls.
P suspends or resumes the cinematic, O toggles world animation while suspended, and
Page Up and Page Down change cinematic speed during playback.

Not ported yet: F3's alternative depth of field (NVIDIA's diffusion DOF, off by
default: compute kernels over structured buffers) and the reverb submix the sound engine
adds (I3DL2). PhysX is replaced by ray casts
against the level's cooked collision meshes, which is all the scripts use it for. Frames
of the original captured under CrossOver look brighter than the port because CrossOver
shows the back buffer as gamma 1.8; `tools/cmp.py` applies that curve before
comparing.

How the original works: [docs/ENGINE.md](docs/ENGINE.md). Building and checking:
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

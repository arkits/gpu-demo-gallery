# Supersonic Sled

A port of NVIDIA's "Supersonic Sled" demo for the GeForce GTX 480 (2010, Direct3D 11,
PhysX, CUDA) to current systems: browsers with WebGPU, macOS and Windows. Written in Rust
with wgpu. A rocket sled with a pilot strapped to it runs down a desert test track on the
Mile High Mesa; hold the throttle and it goes past the speed of sound.

It follows `SupersonicSled.exe` as decompiled: the scene files and how the demo merges
them, the render passes it builds (supersampling, shadows, the composite and colour
correction), the sliders, the sled controller and its forces, the cameras and their
automatic cuts, the pilot's animation clips, the particles and the sounds. It reads the
demo's own scenes (`.nma`/`.nmb`), textures, sliders, curves and sounds; the compiled
shaders (DXBC in the `.bin` files) are translated to WGSL. PhysX is replaced by rapier,
CUDA by the CPU.

Play it: https://supersonic-sled-port.pages.dev

The demo's files are NVIDIA's and are not in this repository. Put the contents of its
install folder (the one with `bin`, `models`, `shaders`, `textures`, `audio`, `util`) in
`data/`, or point `SLED_DATA` at it.

    scripts/dev.sh run      native player
    scripts/dev.sh web      build the browser version into dist/cloudflare
    scripts/dev.sh check    format, wasm build, tests

| Input | Action |
|---|---|
| ↑ (hold) | Thrust: the engine lights, the brakes release and the sled goes |
| ↓ (hold) | Brakes |
| ← → | Cameras: automatic, pilot, two chase cameras, shack, arch, bridge |
| Enter | Back to the start |
| b | Blow up the bridge (switches to the bridge camera) |
| Mouse | The on-screen camera buttons; thrust, brake, reset and "!" (blow the sled apart) buttons |
| Space | Pause |
| m | Mute |
| F11 (native), f (page) | Full screen |

## How close it is

Ported: every scene file the demo loads, all 130 shaders it uses, the render pass graph
including the supersample and composite passes, the sun's shadow map with the demo's
four shadow rigs, colour correction from the sliders, the sky, the heightfield terrain
(drawn without tessellation), the sled's physics (thrust ramp, drag, brakes, the skids held
to the track and breaking off it), the pilot's body and face clips and the clip state machine, the cameras and
their speed-triggered cuts, the jet flame cones, the spline thrust fire, brake sparks, the
thrust smoke with the CUDA stable-fluids grid it rides on (on the CPU here) and the sounds, the HUD (thrust, brakes, speedometer, run time, the camera, controls,
boosters and replay tabs, laid out and scaled as the original's NVGUI does), and the
breakable scenery: above 600 m/s the shack, the bridge, its rubble and track sections
come apart behind the sled, the canyon wall drops rocks, and above 750 m/s the rock arch
can fall, each with its dust and its thousands of CUDA debris chips (bouncing off the
terrain height texture, on the CPU here), following the controller's triggers and
pushes. The bridge holds together with the breakable joints its file describes; the b key
blows it up with the original's seven blasts, and a sled that reaches the gap, or the end
of the track, leaves the rails and blows apart ten seconds later, as the "!" button does
at once: every part flies off on its own, the engine still thrusting and on fire.
The shipped `args.txt` asks for no sled-dust particles, so like the original there is
no sled dust. The original could not be run here for comparison (it needs a CUDA GPU and
renders black under CrossOver), so the smoke follows the decompiled code unchecked.

Not ported yet, so different from the original:

- Hull/domain shader tessellation of the terrain; the untessellated mesh is drawn.
- The emitter particles other than brake sparks, the thrust smoke, the bridge, shack
  and arch dust and the explosion fire (impact, debris, steam, booster, eject); the low-resolution
  particle path (off in the shipped `args.txt`).
- The crates and barrels (and their debris), the debris dust (off in the shipped
  `args.txt`), eject, boosters and the pilot's ragdoll: after an explosion the pilot
  stays seated instead of going limp.
- The SledController's small random shaking forces on the sled's parts: on the track
  the rigid sled cannot feel them; after an explosion they are missing.
- The arch: its pieces are set loose as in the original, but rapier holds the stack of
  boxes up better than PhysX 2.8 with one solver iteration, so it only sags. How far the
  original's arch falls could not be checked.
- Foliage instancing (grass, bushes, large cacti).
- Parts of the on-screen interface: the top menu bar, the replay and booster/eject
  buttons (drawn but inert), the debris, tessellation and replay sliders, the
  disqualified, best-times, hotkeys and about screens; and the attract-mode autoplay
  presets.
- Collision sounds; which loop plays when is reconstructed from the sounds' names.

PhysX 2.8 rigid bodies and joints are rebuilt on rapier; on the track the sled is one
rigid body on a slide (the original holds four skids to the track with point-on-line
constraints and joins its 81 parts with joints). When a skid comes off, the slide becomes
one point-on-line joint per remaining skid; the explosion splits the body into its parts
without the joints between them, as the original breaks them all. Falling pieces miss
the sled while it is on the track, which keeps the slide steady; the original lets them
hit it.

The original's depth-resolve pass, as the files describe it, converts depth with the
supersample camera's projection, which makes every view depth a tenth of the real one.
The soft-particle test would then hide smoke and dust in front of anything farther than
a few metres; the port uses the main camera there.

How the original works: [docs/ENGINE.md](docs/ENGINE.md).

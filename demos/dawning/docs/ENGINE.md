# How Rage Dawning works, and how the port follows it

Addresses are in `Dawning.exe` unless they name a class of `e2mfc.dll` (Remedy's Prism
engine, which exports its classes by name).

## Files

- `Dawning.ras`: R_File's archive. A 32-byte header and two name tables scrambled by a
  seeded byte cipher (`R_File::decryptWithSeed`), CRC-checked; files stored or packed with
  LZSS (`RA->`, 4 KiB window starting as spaces). `src/ras.rs`.
- `atiscript.txt` includes `transitions.txt` and the four chapters (`[Animation - X]`
  blocks): properties, lights, syncs, hides, fades, flashes, particles, UV animation.
  R_Script syntax with `#define` and `#include`. `src/script.rs`.
- Each chapter's folder has a `.kf` (found with `*.kf`, 0x405080) listing its objects:
  geometry (`3DS =`, scale, translate, transform), animations by index (`VUE =`, fps,
  looping, interpolation), and materials (0x433d20).
- Geometry comes from the `.3ds` files (0x43a980). The `.rbs` "Reality_Database" beside
  it is only used for materials and mapping: every 3DS triangle is matched to the RBS face
  with the same corner positions in the same order (0x442750); RBS keeps the vertices with
  y and z swapped and the corners in reverse order. Every face of every scene matches.
- `.vft` is the compiled VUE (0x43e3f0): per frame and node, indices into deduplicated
  3x3 matrices and positions; light positions and colours; morph keys (target meshes at
  +0x11, weights at +0x21, not normalised and sometimes negative); camera position,
  target and roll.
- `guard.skd` (0x434a10): skin vertices with one, a first, or further bone weights.

## Placing things

All coordinates go through one matrix that swaps y and z (0x437630). A mesh's vertices
are in 3DS world space; with the defaults translate and transform on, the object frame is
`(v - T) * inverse(R)` of the mesh's own 3DS matrix, and the animation's matrix and
position place it (0x438110, 0x439020). Frames interpolate linearly, matrices element by
element; looping animations wrap; non-looping linear ones are squeezed by (n-1)/n
(0x4320b0). Each object's frame advances by its own fps every tick (0x407020); the
camera's frame is the chapter's clock for every event.

The camera (0x439c20, 0x43a280) looks from its position to its target with world up,
rolled by the VUE roll; its field of view is the script's FOV, horizontal (P_Camera).
Objects named `world_` (the sky domes) follow the camera.

## Lighting and materials

`[apply]` blocks start from `[default]`; one without `Material=` claims an object the
first time it matches, one with `Material=` always applies to that material (0x440d30).
The flags (0x43fba0) make the layers (0x4433b0): a texture layer blended as none,
additive, multiplicative or by alpha; a shading layer for gouraud; a secondary
environment or phong layer added or multiplied; fog only without vertex alpha and, on
blended surfaces, only when lit.

Lighting is done on the CPU per vertex (`P_VirtualObject::effects`,
`P_PointLight::contribute`): ambient plus, for each light inside its falloff,
`brightness * cos * attenuation`, attenuation 1 inside the hotspot and falling linearly
in the squared distance to 0 at the falloff, clamped at 1. A negative brightness negates
the light's colour (0x405080), so those lights darken. Environment mapping takes the
world normal, phong mapping the view-space normal, as `u = (x + 1) / 2, v = (1 - y) / 2`.

## Effects

- Hides switch objects or meshes at a frame; tag 1 is the Rage logo, a 128x128 sprite in
  the lower right of the 640x480 screen (0x411600).
- Fades set an object's vertex alpha from its start to its end frame and hide it at 0.
- Flashes add a colour rising to the middle frame and falling to the end.
- Syncs start an animation index at a frame of it.
- FlareReflection lights get a camera-facing glow (`gfx/glow000-003`, alpha from the
  `.pcx`) as wide as `FlareReflectionScale`, cycling 25 pictures a second (0x420ac0,
  0x4212f0).
- `Skeleton_X` moves `Skin_X` by its weights, bound at both objects' first frame
  (0x42feb0); the bones are not drawn.

## Choices and open points

- Fog follows the engine's fog object: none before `front + (back - front) * FogCoeff`,
  full at the back plane, per vertex.
- Blended polygons are sorted back to front per triangle; opaque ones are drawn first.
- The transitions run over their duration at the start and after the last frame.
- Not yet ported: lens and glow reflections other than FlareReflection (none are used),
  the educational mode, and the music's fades.

## Particles (`.rps`, PS_RTSystem)

A file (`0x428e10`) is a Configuration (pool size; whether particles are let go into the
world where they appear or stay in the system's frame; what happens when the pool is full)
holding a System (`0x42d6a0`) of pairs: a Particle (`0x42c7d0`: fall and drag, the size and
turn over its life as graphs, its pictures in sets, laid on by alpha, added or multiplied,
`0x42c140`) and its ParticleEmitter (`0x42d170`, `0x42b850`: rate, speed and life as
graphs of a least and a most, a push with a spread, a place with a radius, a duration).
Pictures are files inside the file, each once: later ones come as a name alone.

An emitter (`0x427d50`) runs its own clock from 0 to 1 over its duration. Each step it
lets out the area under its rate graph for that stretch, times the duration, carrying the
fraction over; each particle gets its share of the step already behind it. A particle
(`0x427ab0`) ages, falls (`0x426e30`: half a step at the old speed, the change of speed,
half a step at the new; the script loader hands every system a gravity of 9.81, and drag
stops a particle but never turns it round) and takes the picture, size and turn for its
age (`0x427b00`). They are drawn as squares facing the camera (`0x429df0`), without depth
writes or fog [I], in the order they appeared.

The script (`0x40a1d0`, `0x40ac30`) starts every system with its chapter; one waits out
its `Delay` without moving, starts again whenever `ResetTimeOut` (100000 unless given) has
passed, and after `Repeat` starts is taken away. A system with a `Target` rides that
object's first mesh (`0x40a7a0`); otherwise it stays at its `Position`.

Choices: the program's `rand` is the C runtime's, seeded here per system so that a
moment looks the same every time; the particle field taken for its size in the drag is
inferred; `Scale` and `AllMeshes` are not read (no script sets them). No frame of the
original was at hand to compare with.

An emitter can carry a point light (`0x42d170`: a flag, a graph of its colour, 0 to 255
a channel, a graph of its falloff range, a brightness; `0x427cd0` gives it no hotspot and
puts it at the emitter's place in the system's object). At the end of each step
(`0x427d50`) the light takes the graphs' values halfway through the step and is in the
scene while a channel is at least 1 and the emitter has time left. Two systems have one,
both in the canyon chapter: `morphpoks.rps` and `ati-guardhand.rps`, which light the
floor and the guard at about 138 s and 174 s of the demo.

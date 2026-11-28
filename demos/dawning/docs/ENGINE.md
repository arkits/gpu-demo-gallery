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
- Not yet ported: the `.rps` particle systems (PS_RTSystem, loader 0x42c7d0), lens and
  glow reflections other than FlareReflection (none are used), the educational mode, and
  the music's fades.

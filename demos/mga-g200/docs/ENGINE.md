# How the MGA-G200 Tech Demo works

Everything here was read from `Matrox.exe` and `Matrox.vd` (its Direct3D driver DLL) with
Ghidra through REA; addresses are the exe's unless marked VD. Notes with every address and
constant: `_rea/g200/NOTES.md` in the gpu-demos workspace.

## Files

`Matrox.dat` is a "cLib!317" archive (`src/dat.rs`): a chain of 0x13c-byte directory
entries obscured with a 1 KiB pad made from a fixed string (FUN_00416750) plus a second
xor of the first seven words, contents enciphered in 8-byte blocks by a LOKI-style
Feistel cipher (tables FUN_00416920 from GF(2^8) powers, keys FUN_00417bf0 /
FUN_00416e60, block FUN_00416cb0), then deflated. 82 files: 3DS scenes, JPEG pictures,
and `matrox.wav`.

## Engine (exe)

- Row vectors, 3x3 rotation then translation; a child's world is `local * parent`
  (FUN_00413390). New children go first in their parent's list, which sets draw order.
- 3DS (FUN_00448060, chunk table 0x4613d8): vertices `(x, y, z) -> (-x, z, -y)`, face
  corners reversed, v negated, a u/v seam fix for wrapped faces (FUN_00410530, `ceil`),
  one record per object; normals are every face's unit normal summed (no smoothing groups);
  only diffuse colour, two maps, two-sided and flat/Gouraud are read from materials.
  The last local-axis origin read is subtracted from the next meshes and added to lights.
- Keyframes (FUN_00459990): TCB position and scalar tracks with the exe's own continuity
  formula and ease; rotation keys accumulated from axis-angle, the first key ignored,
  squad whose both inner points come from the key before the span (FUN_00448c90). No
  scale tracks. Roll keys are degrees turned into negative radians at load
  (FUN_00447d70); FOV keys stay degrees. Camera targets: the target node's world position
  from its last draw.
- A camera's near/far ratio (+0xcc), which the clipper uses, is only set by the near and
  far setters; the seabed's sky camera never calls them, so it clips nothing in front.
- Visibility per mesh (FUN_00411610) with the exe's squared-against-linear distance test.

## Pipeline (VD)

Per face (FUN_10042400): back faces dropped against the camera position in object space,
vertices to a unit frustum (x scaled by 0.75 * zoom / far for 4:3), outcodes, Gouraud
lighting from ambient plus point lights `(mult / |d| - mult / range) * dot(d, n)` with
inward normals, clamped by integer compare; sphere-mapped UVs from the object-to-camera
rotation; Sutherland-Hodgman clipping on the six planes; projection to 0..1 screen space.

The renderer (vtable 0x10048320) turns materials into D3D5 states: blend codes
(FUN_10005280), Gouraud or flat, CCW culling unless two-sided, constant colour for shading
0, texture handle from the last changed of two maps, filtering by the texture's flag.
Transparent materials drawn with z writes on are deferred to the end of the scene and
drawn in order with z writes off. Fog: the driver has two paths chosen by a device
capability. Table fog sets LINEAR and straight after EXP with density 0.5 (a faint haze);
vertex fog writes a linear factor from the scene's start to end into each vertex's
specular alpha. Footage of the original on a G200 shows the heavy linear layering, so the
port uses the vertex path.

## Parts

Seabed (FUN_00408bf0 / FUN_00409530): 28 terrain tiles cut from a 2048x2048 picture, a
procedural 128x128 caustic texture regenerated every frame (FUN_0040b550: four sines,
seams blended, height differences looked up in a 565 table), a sky dome drawn through a
camera at 1/10000 scale, a light trailing 119 sparks (FUN_0040bbb0), two sets of
expanding rings attached to that light, white fog closing in, fades from and to black.

Clouds (FUN_00406d80): four textured planes, each its own scene and camera, added with
their alpha keyed to a rising camera.

Globe (FUN_00407c60): earth, a 2% larger cloud shell, a blue sphere (24x24, spherical
mapping) whose texture alpha grows, two comets of 70 sparks; the camera's zoom is copied
to the other three scenes once at set-up.

Logo (FUN_00406660): 64 leaf quads stretched into rays turning about the centre with a
glow, the two halves of the Matrox logo wiped on, "Powered by" fading in, stars behind.

Timeline (FUN_004027d0): the intro runs until the seabed clock passes 12600, the clouds
start at 10000 over it; the second loop runs on the globe's clock (logo at 9000, Powered
by at 10500, fade from 20000, end at 22999) and then everything is reset and the music
restarts.

## Choices and limits

- Many ramps advance per frame. The port runs the logic at 60 frames a second, the
  refresh of the 640x480 fullscreen mode the original asked for.
- Random numbers use the exe's generators (MSVC `rand` reseeded with 91 by the rings,
  two private ones) in the order the exe calls them at 60 frames a second.
- The spark flare raises two factors to the power of an uninitialised stack word (a heap
  pointer, in the millions); the port uses its limit (0 below 1, 1 at 1).
- In the seabed and the second loop the frame clears only depth; pixels nothing covers
  keep what was there. The port keeps its picture between frames to match.
- Textures are reduced to RGB565 and resampled to a square power of two as the exe does;
  the original's 16-bit frame buffer and dithering are not reproduced.
- The ring texture's start angle comes from the ring's heap address; the port uses
  plausible addresses.
- Not ported: the GDI launcher with its splash screen and the in-demo settings overlay
  (resolution, filtering, buffering).
- Compared with footage of the original (not run here: under CrossOver its DirectDraw
  set-up wants a 640x480 fullscreen mode Wine's windowed desktop does not offer).

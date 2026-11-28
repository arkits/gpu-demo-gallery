# How Matrox.exe works

Read from the program: a full Ghidra decompile of Matrox.exe, with disassembly where the
decompiler lost x87 arguments. Addresses are the exe's. The port was then compared with the
original running under Wine (CrossOver) and matches it frame for frame through the show.

## Files

- `data\data5.pdi`: a PDI1 archive (pdi.cpp): a directory of 0x44-byte entries, kind 8 for a
  file, offset from the data start at +12, size at +16, name at +20. It holds the 30 model
  hierarchies (the installed `.hrc` are empty placeholders), 76 Softimage `.pic`, 15 IFF ILBM,
  13 TGA, `SONG.WAV` and a nested archive.
- The Softimage database: one folder per chapter. `SCENES\A.1-0.dsc` (text) lists the elements
  of each chapter and the relations between them; `ENVIRONMENT` marks hidden models
  (`DISPLAY 0`: the animation rigs). Binary "tinyFiles" (big-endian, a 0x58-byte header, an
  optional PROT table of each record's field order): `.hrc` models, `.mtr` materials, `.txt`
  2D textures, `.shp` shapes (a base mesh then N keyed meshes), `.ani` fcurves; `.lig` and
  `.cam` are streamed tagged fields.
- Relations used: 300 model-material, 401 material-texture, 112 model on a path spline,
  1111/1116 camera position/interest models, 2111 light position model, 200 model-shape,
  15000/15005/15008/15010 animation of models, textures, lights, shapes.

## Scene (si_Scene 0x4510c0)

- Lights are DKit light structs: position (field 7), colour (3), inner and outer radius
  (fields 4 and 5). Lights with neither animation nor a position model are skipped ("light is
  static"): the fairy, bumpstone, bumpchest and mushroom lights remain.
- Models (si_Model 0x4497e0): flags from names: `_w` water, `_ref` drawn in the reflection,
  `_rl` lit, `_cp` clipped, `kuliss` sorted 300 farther, `bump*` bump mapped by their light,
  `bumpstone` casts shadows, `expanimnull` carries the fairy's glow. With `force_lighting`
  every model but the fairy's is lit. Materials: `_d` two-sided, `_at` additive.
- **Static rotations**: si_Model takes the stored angle as radians (x 1/pi x -180) while DKit
  keeps the file's degrees, so every static pose turns by -57.3 times its angle. The camera rig
  depends on it; with any other reading the flight goes elsewhere.
- Animation (0x449f10): fcurves (constant, linear, Hermite with slopes; constant, linear or
  cyclic extrapolation) for scale, rotation (degrees, negated), position (z negated); path
  models follow a Bezier spline (key handles in the HRC) by arc length (256-entry table).
  Shapes blend positions between two keys by the MDL_SHAPE curve.
- Camera (0x447160): eye and interest from the two rig nulls; 65 degree horizontal field of
  view, near 0.1, far 200.

## Drawing (si_Render)

- Every vertex is transformed and lit on the CPU and handed to Direct3D as a transformed
  vertex. A triangle with any vertex behind the near plane is dropped, not clipped; backs are
  culled on the CPU. Vertex colours are the file's nibbles, halved for MODULATE2X.
- The fairy light lights vertices within its radius: (1/d - 1/radius) x facing x 255 x colour,
  saturating; it flickers by the `fairy_colour_*` and `fairy_radius` settings.
- Textures are 16-bit as shipped (RGB565 pictures, ARGB1555 opaque .pic with magenta clear,
  ARGB4444 blending .pic), every mip level box-filtered from the reduced first level.
- Bump models: base texture, a V8U8 bump map of the height picture, `envmap3.tga` perturbed
  (matrix 0.35 x (sin 3t + 1) for the chest; for the stone the exe passes a pointer's bits,
  a denormal, so in effect no perturbation).
- Order of a pass (0x451640): a black quad at depth 0.999, opaque models, then (main pass) the
  water and the stencil shadows, then transparent models sorted far to near with the fire's
  particles among them (keyed with whatever model matrix was last set), the other particle
  systems, the sun's lens flare.
- Water (0x453480, 0x4537c0): the scene rendered at 512x512 with the camera flipped through
  y = 0 (only `_ref` models), then the water mesh with the bump map scrolling and the
  reflection looked up by screen position.
- Shadows (0x451aa0): silhouettes of the stone from the bumpstone light, extruded 1.5 units,
  counted in the stencil, then a quarter-black screen where the count is set.
- Particles (0x43a3d0, 0x43a8e0): nine emitters (two fairy halos, chimney smoke, waterfall
  water and splash, fire, mushroom spores from 78 to 81.5 s, two magic sparkles on the moving
  light), each advanced in every pass (so twice a frame), sized and coloured per kind with
  the C library's `rand()`.
- The halo on the fairy (0x450400), the flare at the fixed sun (7, 19, -62), the one-second
  fades, and the end at 123 s.

## Program

The menu (menu.cpp): five buttons, panels that grow from them (instructions, scrolling
credits, the rally logo), the arrow cursor. Start shows the loading picture, then the show;
after it `dice.tga` and `matrox.tga` fade in for two seconds each and the menu returns.
`SONG.WAV` loops from the start.

## Not ported

The developer keys: free-fly camera and its bookmarks (`campos.bin`), the statistics overlay
and its font, F1-F8 display mode switches, F5/F6 filter and bump toggles, screenshots and
recording. The G400 check is not needed. The show renders at the window's largest 4:3 size.

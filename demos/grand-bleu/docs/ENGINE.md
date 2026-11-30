# How Grand Bleu works

From Ghidra decompilation of the original program and the staged files; no original binaries were run. `[I]` marks inferences.

## How Grand Bleu draws (so far)

Each animal is a `.BOF` whose root is a `Seq` of 30 or 40 poses
(`flipper.exe` loads them in `0x401ba0`); the program sets the pose itself,
and the port plays them at 30 a second. [I]

With water reflections on, its default (`0x401020`), every shape is changed
after loading (`0x4039a0`): a material with a texture becomes preset 1, the
texture alone, unlit, and gets a second pass that multiplies the water light
over it (`0x401330`: preset 0x10d, `light1.3df`, coordinates 0.012 a unit of
world x and z, `0x4467a0`). The light's offset is ten times the cosine of a
phase that gains 0.01 a frame (`0x401860`). Untextured parts stay lit by
ambient 0.3 and a (0.7, 0.7, 0.8) light along +x. Fog is (0.1, 0.1, 0.4)
from 350 to 900. The files' own textured materials (diffuse 0, 1, 1) are
never used as they are.

### Not ported yet

- The terrain, built from `t_terr_5.ppm` and four height-banded textures
  (`0x40aa70`), the plants and corals.
- The animals' paths, schools, the automatic cameras and gravity.
- The soundtrack.

The camera distance and the clear colour (the fog's) are the port's own. [I]

## The ATB engine (shared by the ATB ports)

ATB, 3dfx's Arcade Tool Box, is linked into each demo's `.exe`. The
addresses below are `wiz.exe`'s unless a section says otherwise; the other
ATB programs hold the same code at nearby addresses.

### Scene files (`.BOF`)

`crates/atb/src/bof.rs` reads them. `atsLoad` (`0x414620`) checks `BOFM`
and version 2, then reads objects until an id of 0 (`0x411440`): each is
its id (counting up from 1), its class name as a counted string, then the
class's fields as that class's loader reads them (vtable slot 0x24). The
stream is big-endian and unpadded. References between objects are ids,
turned into pointers after loading (slot 0x28).

| Class | Fields (after the parent's) |
|---|---|
| Node | two words (a draw mask among them), name, bounding sphere |
| Group | version 1, a 16-bit child count, child ids |
| Frame | version 1, a word, a 4x4 matrix (row vectors) |
| Seq | version 1, bounce, counted, seconds a child, offset, repeats |
| LOD | version 0, centre, ranges (`0x416050` picks the child whose range is the largest below the eye's distance) |
| Anim | version 1, current frame, frame count, id of the matrices (an `Object` block of frames × children × 16 floats) |
| Shape | version 1, (material, geometry) pairs |
| Image | `AtrImg`: Glide format, size, mip levels, file name, texels, and a 256-entry table for palette/YIQ formats |
| Texture | version 2, a handle, image ids |
| Material | `atrMaterial`: 79 words of Glide state (one of them a byte) |
| TriSet | `atrTriSet`: strips of up to 62 vertices of 16 floats, triangles packed as three bytes in a word, and optionally a light-map picture per triangle |
| CMesh | `atmCmesh`: a collision mesh |
| Object | an opaque block of words |

Every staged `.BOF` reads to its last byte. Earlier notes called the object
graph a memory dump with baked pointers; it is not.

A vertex's 16 floats are position, normal, texture coordinates, then a
colour (rgb or rgba); the other slots hold second and third texture
coordinates where a material asks for them.

### Materials and drawing

`atrMaterialRealize` (`0x4326a0`) maps a material's words straight onto
Glide: `grTexCombine`, `grColorCombine`, `grAlphaCombine`,
`grAlphaBlendFunction`, alpha test, chroma key, cull, clamp, filtering and
depth mask. The port's `glide` fragment program evaluates the same combine
equations, and its pipeline state takes the same blend factors, so each
material looks as its words say. `atrMaterialSetup` (`demoroom.exe`
`0x420830`) builds materials the programs make in code from flags: the low
byte picks a texture set-up, 0xf00 the blend (0x100 multiplies), 0x3000
the colour combine, 0xc000 where colour comes from (lit, vertex colours or
a constant).

Texture coordinates come from the material's mode (`0x4326a0`): the
vertex's own (0x1000-0x3000), a sphere map from the reflected eye ray
(0x4000, `0x43c650`), the per-triangle light-map corners (0x5000,
`0x44ab40`) or a projector's frustum (0x6000, `0x43cb10`).

Lighting is per vertex on the CPU (`0x41e710` sets it up): emissive colour,
plus ambient lights times diffuse, plus directional and point lights by
Lambert's law; a specular term uses the material's shininess word. [I] for
the specular exponent's exact use. Vertex-coloured materials take the
colour slots instead.

Depth is Glide's w-buffer with a less-or-equal test (`grDepthBufferMode(2)`,
`grDepthBufferFunction(3)`; `race.exe` `0x42cb90`): 16 bits holding the eye
distance as a float with a 4-bit exponent and a 12-bit mantissa. Decals that
lie on a car's body round to the same value and, drawn later, win. The port's
shaders write that same value as the fragment's depth; a finer depth buffer
made the decals flicker.

The screen goes through the Voodoo's gamma table, which `grSstOpen` fills
with 1.7 (`sst1InitGamma(1.7)` in the Glide built into `_FLIP.exe`; none of
the programs change it), so every colour reaches the screen raised to 1 / 1.7.
The port applies the same as the frame goes to the window (`gl.rs`,
`GLIDE_GAMMA`). The other programs load the Glide DLL, which is not among
their files; that it opens with the same 1.7 is inferred. [I]

The camera (`rcamera.c`): horizontal field of view 60 degrees by default,
near 1, far 65535, looking along its frame's z with y up; the view is the
inverse of its frame (`0x41e480`). That angle spans the original's 4:3
screen. The port keeps the 4:3 vertical view in a wider window, which then
shows more at the sides; a narrower one shows more above and below.

### 3D Studio and VQ models

`tdstoats.c` (`atsflip.exe` `0x410630`) and `vqtoats.c` (`0x40d510`) turn
`.3ds` and `.vq` files into the same objects; `crates/atb/src/tds.rs` does
the same, with the same presets, colours and axes.

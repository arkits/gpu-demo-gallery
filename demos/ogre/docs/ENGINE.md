# Ogre engine notes

From static analysis of `bin/Spellcraft.exe`
(sha256 `902a9634ef8cb8a4dfc55075139a0d6099c27afe9b625009813ad0ef3a767f81`):
`npx -y rea-agents@6.10.1 decompile-all` (2351 functions) plus a Ghidra
project (`_rea/gp/spellcraft`) whose scripts also decompile every function
that only a vtable reaches (3569 in all). The program was never run. Function
names below are Ghidra's. [V] marks what was read in code or checked against
the data, [I] what is inferred.

## Files

`bin/args.txt` opens `models/boss_scene_nv31.nmb` at 1024x768 with
`audio/ogreWurly.wav`, then merges eight files. Only their animations are
merged (`FUN_00469ddc(.., 0x800, ..)`, bit 11 is the animation list) [V];
channels find their targets in the first scene by name.

`src/tree.rs` reads every file to its last byte. Corrections made against the
program: `GeometryKeyframe` and `TransformKeyframe` both start with a double
time (`+0x28` in `FUN_0050be98` / `FUN_0050c138`); a `TransformKeyframe`'s
second field is a nested `MaxTransform`. The scene's last list is its menus.

## Transforms and animation

- `MaxTransform` (`FUN_004bb5fc`): quaternions are filed (w, x, y, z) and the
  program negates w, so the turn is the conjugate. The matrix is
  Z_UP · T · E · R · Q · S · Q⁻¹ with Z_UP the (1 0 0)(0 0 1)(0 −1 0) turn to
  Y up, E a uniform scale by the parity sign `extra` (−1 on the right eye),
  Q the scale axes [V].
- `MatrixTransform` matrices are filed row by row [V].
- Transform keys (`FUN_004bb45c`): translation and scale move evenly, the two
  rotations and the sign jump at the half-way point (no slerp) [V]. Keys
  are 0.04 s apart.
- Geometry keys blend their arrays evenly (`FUN_0050be98`) [V].
- A channel does nothing before its first key; after its last it holds it.
  The program steps everything to 0.4 s on its first frame, so channels that
  start by then show their first key; on later passes the previous pass's
  end is held until the first key [V].
- All 17 animations start together; when every channel has passed its last
  key (about 40 s) they all start again and the soundtrack restarts from the
  top (`FUN_0040819c`) [V].
- Creep visibility is switched by the program, not the data
  (`FUN_004087e8`, t = time − 0.02 − start): creep A 8–39.48 s, B 8–28.22,
  Bx 28.22–30.56, C 14–16.62, Cx 16.62–19.62; the string shows from
  38.8 s, when the ogre climbs it [V].

## Cameras and the light

- `NVOrbitNavigator` (vtable `0x643b74`): orientation = yaw about Y · pitch
  about X, position = centre + turn · (0, 0, distance). The view camera
  starts at centre (−8.28, 65.6, 0), distance 372.3, distance 0.1–700, and
  never below its centre [V].
- Left drag turns π per window width; the last movement keeps turning after
  release until the next press. Right drag zooms and middle drag pans at a
  speed set by how far the mouse is from where it was pressed
  (`0x44b590`, `0x44b7e0`) [V]. `C` swaps in the fly navigator (`0x643bdc`).
- The shadow camera has its own orbit: centre (40, 35, −45), distance 500,
  pitch −30°, yaw 45° (`FUN_00409880`). Every frame the key light's direction
  is set to that camera's +Z (`FUN_00408aac`), so the light is
  (0.612, 0.5, 0.612), not the filed (1, 1, 1)/√3 [V]. `L` or the
  navigation menu moves it; `s` looks through it.
- Projection `FUN_00485398` is gluPerspective. Both cameras file a field of
  view of 0.7 rad and aspect 1 without `useScreenAspectRatio`, which is
  the only case in which the program sets the aspect from the window
  (`FUN_00412bb8`), so the picture is stretched to the 4:3 window [V].
  The port keeps that as the `V` key's third fit. By default it uses the
  window's aspect instead, keeping the 0.7 rad height on wide windows and
  0.7 rad width on tall ones, so at least the program's view always shows;
  the second fit draws the program's square view unstretched with black
  bars. The menu still spans the whole window, as in the program.
  camera1's near plane is dynamic; the port uses 1 [I].

## Drawing

Shaders are translated line by line in `shaders/ogre.wgsl`; `bump_f` and
`bump_occ_f` come from the `.fp30asm` files the scene names, not the Cg.

- `TransformParam` properties (`FUN_0044f8d8`): 1 proj, 6 view⁻¹, 7 model,
  9 viewProj · model, 10 window · viewProj(pass camera) · model, 42
  (view · model)⁻¹. The body is tessellated in eye space with 1/6/42; the
  port keeps it in object space, which comes to the same [V]. Each matrix
  uses its own parameter's transform (the earring's shadow matrix is the
  belt's, as filed) [V].
- `LightParam` property 0 is the light's diffuse colour (1.3, 1.15, 0.9),
  4 its direction [V]. Program-level params give `shadowAmbient` 0.5, 0.5.
- The shadow pass draws 19 shapes with `transform.vp20`, no colour and
  glPolygonOffset(4, 512) into a 1024² depth map from the shadow camera
  (near 10, far 1000). The map clamps to its border (`wrap` 2 →
  GL_CLAMP_TO_BORDER, `FUN_0051a780`), and the program never sets a
  border colour, which by the GL rules would shadow everything beyond the
  light's frustum. Captures of the original on a GeForce FX 5200
  (YouTube `I70tSO-SwhE`, `t54nn5UYpEw`; frames in `_rea/ogre/ref`) show
  the ground lit to the horizon instead, so the port counts points outside
  the map as lit [V by video]. With that, sky, horizon, lit ground and
  shadow match the captures to within a few levels.
- The ground blends with srcBlend 5 / destBlend 4 = GL_ONE_MINUS_SRC_ALPHA /
  GL_SRC_ALPHA (`FUN_005183b4`): its texture's alpha is 0 in the middle and
  1 at the edge [V]. It is drawn after the other shapes (sort type 1) [I].
- Alpha test `alphaKill`: GL_GREATER 128 (`FUN_00518674`) on the skirts [V].
- Culling: `_CullDefault` back faces [I], `cullCW` for the mirrored eye.
- Wrap 0 is clamp to edge, 1 repeat [V]. fp30 fixed-point results clamp
  to [−2, 2).

## Subdivision

`SubdivisionIFS` files a quad control mesh and a second index set over its
texture coordinates. The body is adaptive (tessellation precision 1); the
port takes two uniform Catmull-Clark steps of positions and of texture
coordinates on their own faces [I]. The clothes file level 0 and no adaptive
tessellation, so they draw their control meshes [V]. Normals and tangents of
subdivided meshes are computed from the result [I].

## Menu and keys

The scene's `rootMenu`: display (shaded, wireframe, points), navigation
(camera, light), controls (pause, slow-mo, music, sliders, reset), the NVIDIA
badge and the Yeah! the movie logo, and a slider panel (bump scale
(v − 0.5) · 6 and specular colour 2v on the boss only, `0x40f7c4`,
`0x40f814`). Keys (`FUN_004076fc`): Space/P pause, O slow motion (×0.25,
music too), F held ×4, A music, W wireframe, M sliders, C/c cameras,
L/S light, s through the light, r reset, Esc quit [V].

## Left out or approximate

- Digit keys restart a single animation; not ported.
- The menu's exact layout code was not read: radio groups stack below their
  position, slider knobs are drawn a slider-height tall [I].
- Adaptive tessellation, the dynamic near plane and the shadow bias units
  (24-bit integer depth in the original) are approximations [I].

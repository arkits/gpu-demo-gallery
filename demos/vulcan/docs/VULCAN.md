# Vulcan's own code (vulcan.exe)

Addresses are vulcan.exe's. The demo object is a global (`0x5ad624`); offsets below are into it.
Field-index globals are named by `_rea/next7/fieldmap.py` (`fields-vulcan.txt`).

## Start

- `0x40e6f0` reads `bin/args.txt`: scene file, width, height, colour/depth/stencil bits,
  samples, fullscreen, idle seconds. GLUT callbacks: keyboard `0x40cbc0`, special `0x401230`,
  mouse `0x4011d0`, motion `0x401210`, passive motion `0x401a90`, reshape `0x401a20`, idle
  `0x40d0a0`.
- `0x406b00` merges `..\models\custom.nmb` then `..\models\vulcan_anim.nmb` into the scene.
  Cameras: `Vulcan_cam_1Shape` (+0x1d0) and `cameraShape1` (+0x1d4): dynamicNear and
  dynamicFar off, near 0.1, far 1e6; `spotLightShape1_cam` (+0x1d8): near 500, far 3000.
  `RotCubeX` (+0x1dc), `Waist_group` (+0x1e0). A 2000-vertex buffer for the fireflies (+0x19c).
  Parameters it drives: `g_flicker` of vul_leather_f (+0x1ec), vul_ground_f (+0x1e8),
  vul_phong_f (+0x1f0), vul_armor_f (+0x1e4); `g_flameIntensity` of vul_phong_f;
  `g_grainOffset` of vul_composeflames_v (+0x1f8); `g_glowarea` of vul_blur_y_v (+0x204) and
  vul_blur_x_v (+0x208); `g_blurdivider` (+0x1fc) and `g_globalblur` (+0x200) of vul_blur_f;
  `l_glow` of the hammer heads (+0x29c, +0x2a0), anvil and slag.
- `0x40d8c0` passes: SceneRenderPass +0x1ac, BlurX +0x1b0, BlurY +0x1b4, Fire +0x1b8,
  HeatRenderPass +0x1bc (not in the shipped scenes), nvPrimaryRenderPass +0x1c0.
  `FireflyPlaneShape…` loses its first geometry (`0x40d7a0`). FlamesShape joins the Fire
  pass and BlendAdd's alphaMask becomes true. The scene pass clears colour to (0,0,0,0).
  FFshape joins the scene pass. The primary pass stops clearing colour, clears depth to 1,
  and gets FinalComposeShape.
- Skinning: every transform's +0x38 is the inverse of its world matrix at rest (`0x44a1f0`);
  TransformParam map 23 is world · +0x38 (`0x446db0`).
- `0x40c920` resets: many parameters (below), `0x40c880(0)` starts animation 0, and the
  animated camera `Vulcan_cam_1Shape` goes on the primary, scene, fire and heat passes
  (`0x406570`).

## Each frame (`0x40d0a0`)

dt = now − last (0 at first), times +0x240 in slow motion (+0x23f). `0x4057f0`/`0x4058a0`
move things with `Waist_group` (+0x1e0). Unless paused (+0x23c): dt clamped to 0.05 for the
particle systems at +0x34 (`0x410b10`, `0x410560`, `0x410610`, `0x411790`) and `0x404fd0`.
`g_glowarea` ← +0x20c and +0x21c. Sparks `0x417da0` (+0x290). Timeline `0x4090f0` (movie
time +0x258 += dt, finished animations). Viewer update and draw. Movie time > 76 → `0x40c880(0)`.

## Firelight (`0x404fd0`)

Every unpaused frame with the frame's dt: b += 50·dt, a += 13·dt (floats, from 0);
s = |(sin a + sin b)/2|; f = 1 − 0.3 s. `g_flicker` of vul_phong_f, vul_armor_f and
vul_leather_f = (0.658585012 f, 0.160549998 f, 0, 0); of vul_ground_f, with g = 1 − 0.15 s,
(0.39138943 g, 0.01953125 g, 0, 1).

## Emitters and schedules (tail of `0x40a000`)

`tools/emu_setup.py` runs 0x40a4ab–0x40c867 under Unicorn with the vector pushes, the emitter
constructor `0x408ea0(type, points, transform, rate, 105)` and `0x410700` hooked, and prints
what it builds. 15 emitters: type 1 on polySurface1 (17 points, rate 17), Squares_head_particles
(2, 2), polySurface4 (4, 4), polySurface2 (4, rate 25/4 = 6); type 2 (rate 0, switched on
by the timeline) on the shoulder plates and spikes, hands and forearms; type 3 on the hooves
(+0x284, +0x288; +0x50 = 20 and 40) and `Vulcan_hammer_head_R` (+0x28c, +0x50 = 40), with
rate curves (+0x5c). Curves +0x294 and +0x298 (hammer glows), +0x2a4 (global blur). The
timed list (+0x24): rates 16, 4, 8, 8, … for the type-2 emitters.

Curves are (double time, float value) pairs. Lookup (`0x40fc60`, search `0x40f540`): i is
n−2 when t ≥ the last time, else the binary search's lower index (0 before the first). No
write when i = n−1 or n ≤ 1; t > t[i+1] → v[i+1]; t < t[i] → v[i]; else
v[i] + (v[i+1] − v[i])·f with f = (t − t[i])/(t[i+1] − t[i]), 0 if t − t[i] ≤ 0.

## Timeline (`0x4090f0`), when not paused

movie += dt. Finished animations leave the active list. Unless the previous movie time is −1
(the first frame): crossing 35.16 s turns each timed emitter's rate on, crossing 37.86 s off.
Emitters +0x284, +0x288, +0x28c take their curve's rate. `l_glow` of the left (+0x29c) and
right (+0x2a0) hammer heads = (0, 0, 0, curve +0x294 / +0x298). `g_globalblur` (+0x200) =
0.5 · curve +0x2a4 in all four. Previous movie time ← movie.

## Particles (system at +0x34)

CRT rand (seed 1, never reseeded; one sequence for everything). Particles are 0x94 bytes:
+0x08 scale, +0x0c, +0x10 age rate, +0x14 position, +0x20 previous position, +0x2c force,
+0x3c age (dies at ≥ 1, 0x57dda0), +0x40 dead, +0x44 texture row, +0x48, +0x4c random bit,
+0x50, +0x54 size, +0x58 growth, +0x5c, +0x60, +0x64, +0x68, +0x6c, +0x70, +0x74,
+0x84 child kind (−1 none, 5), +0x88 child age, +0x8c emitter, +0x90 point index.
Spawners: `0x40f5d0` (the draw-order marker), `0x40f720`, `0x40f8c0`, `0x40fa40`,
`0x40ff30` (child), `0x4100d0` (type 7). Emission `0x410250` per emitter by type 1, 2, 3, 7;
update `0x40fe00` (Verlet `0x40fd30`, gravity (0, 120, 0) at 0x5d43d0, following the emitter
point by 1 − +0x6c), children `0x4105b0`. Per frame: `0x410b10` (emitter points to world,
velocities), `0x410560` (emit), `0x410610` (update, free the dead), `0x411790` (previous
points ← points). Drawn by `0x411200` on FlamesShape: `0x4107d0` collects and depth-sorts
(bubble sort), `0x410b60` writes quads (a2v.objCoord, a2v.colorTex0, a2v.alpha) through a
256-entry fade table from `smokefade.tga`'s red channel.

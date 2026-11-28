# How Clear Sailing works

Addresses are in `bin/PirateShip.exe` (InstallShield 6, 2004; PE x86, image base
0x400000, sha256 `4725c110…b3df`), decompiled with REA 6.10.1 (Ghidra 12.2, all 6226
functions) and read function by function. The program was never run: its Cg profiles
(`vp30`/`fp30`) need NV3x OpenGL extensions that no current Mac or Wine offers, so there
are no reference frames. [I] marks inferences; everything else was read in the code or
the data.

## Files

`args.txt` gives the window, HDR on, the scene target (1024×512, 4 samples) and the
reflection target (512×256), then the scenes: `PS_03_19.nmb` (the ship: 69 meshes, the
shadow and main passes), `sail_animation.nmb` (18 morphing sails), `ropes.nma`,
`foamy_ocean.nma` (ocean, chopiness pass, sky), `reflection.nma`, `menu.nma`,
`smoke.nma` (smoke and debris systems, the cannon positions `pCube*`) and `pirates.nma`
(the splinters). `src/nmb.rs` and `src/nma.rs` read every scene to the last byte.
`sliders.txt` overrides the 38 menu sliders.

## The frame (`FUN_00422e00`)

- Time: real dt (0.1 on the first frame) times the time scale, `(4 × time_slider)²`,
  accumulates `T` (`DAT_005bcd58`) and `D` (`DAT_005bcd60`). The ship sails +z at 30
  units per scaled second. When `D` passes 100 the world is recentred: the ocean's
  phases shift (`FUN_0040b320`), particles and the camera move back by 30·D.
- Ship physics runs on *real* dt, the ocean and particles on scaled time.
- Pass order, as `FUN_00424580` queues them: chopiness, shadow, reflection, the main
  pass into `sceneColorTex`, then `FUN_00421ea0`'s HDR passes and the menus.

## Ocean (`NVOcean`, `src/ocean.rs`)

- 45 waves (`FUN_0040dbf0`), with the C runtime's `rand()` seeded by `GetTickCount()`:
  wavelengths log-stratified over 20–5000, direction `sign(r)·r²·π/4` from +x,
  amplitude 0.01·λ, deep-water speed `√(9.81 k)`, random phase. The port seeds from
  the clock too; test frames use seed 1.
- Gerstner displacement (`FUN_00402de0`) scaled by the amplitude and displacement
  sliders; each grid row drops the waves that would alias at its spacing
  (`FUN_00402e90`) and turns phases incrementally along the row (`FUN_00401750`).
- The 150×150 grid is projected from the camera (`FUN_0040bb80`): corners where the
  frustum planes (stored near, far, left, right, top, bottom) cross `y = min(eye.y −
  100, 0)`, edges pushed out while waves would show past them (`FUN_00403440`,
  `FUN_0040ad20`), rows spaced evenly in the camera's angle (`FUN_004037f0`).
- Normals and chop (`FUN_00402960`): chop is `(fold₁ + fold₂ + 2 − (1 − foam)⁵)·100`
  plus the bow and stern wake. `choppy_ocean` carries it from frame to frame through
  `chopinessTex` (its `1/256` offsets are integer zero in Cg). `ocean.fp30` mixes the
  sky cube, the ship's reflection (intersected with `shipPlane`), foam and fog.
  `shipPlane` (`FUN_0041a6c0`) passes through the ship with the reflection camera's
  +0x44 as normal: the second of the frustum planes cameras keep at +0x34, the far
  one, so it faces back along the mirrored view.
- Heights for the ship and the camera invert the horizontal displacement
  (`FUN_004030f0`).

## Ship (`src/ship.rs`)

The rigid body at `DAT_005c33f8` (constructor `FUN_00426ec0`): eight sample points
(`FUN_00427270`) measure how deep the hull sits, giving buoyancy, pitch and roll
torques and water damping; ten substeps a frame (`FUN_004278f0`). The sliders set
center of mass, depth, mass, rotational damping and the "universe scale"
(`FUN_0041a1a0`). `RootNode` turns in Maya's yxz order about the center of mass.

## Lighting and passes

- Shadow: `spotLightShape1_cam` (fov 0.2, near 4000, far 6000) on an orbit 5000
  away (elevation −0.1, azimuth 0.3) around the ship + (0, 250, −200). `_white` with
  `glPolygonOffset(16, 16)`; the port stores depth in a color target and filters the
  comparison over four texels as NV3x does.
- Ship (`blinnAmbientBumpCubemapShadow`, bump ×10), lanterns and windows (`Glow`) and
  sails (two-sided, bump ×5, light through cloth): ambient maps
  `textures/ambient/<transform>_ambient.tga` (`FUN_00420aa0`), diffuse and specular
  vertical-cross cubes (`cloudy_sunset_vcross_*`), sun, water bounce, fog. The bump
  maps are signed bytes in file order.
- The crosses (`CubicCrossTexture`, cut by `FUN_0042ce80`, uploaded by
  `FUN_00436490`) are read in the file's row order with faces `s` square: the strip
  at rows `s..2s` gives +X, −Z and −X left to right as they are; the middle column's
  blocks at rows `0..s`, `2s..3s` and `3s..4s` give +Y, −Y and +Z turned half round.
- Reflection: the camera mirrored in y = 0 draws `reflection.nma`'s 19 shapes with
  alpha 0.5 (`g_alphaBias`), lanterns 1.
- HDR: the main pass writes a brightness in alpha (`|c|² − 3` for the ship,
  `|c|² − 2` for water, `r²` for the sky). `blurxAlphaMul` (9 taps weighted by alpha)
  into ½ size, `blury` (5 taps) into ¼, `comp` screens ¾ of it over the scene.
- Slider callbacks (`FUN_00423830`): fog near/far `1 ∓ e^(−10v)`, lighting
  `v²·{6, 4, 4, 8}`, smoke size and grow ×100000, and so on.

## Camera (`FUN_0044db50`, `FUN_00417670`, the manipulator `0x533690`)

An orbit: distance 2000 (100–10000), elevation −0.05 (±π/4), azimuth −2.985, target
(0, 100, −200) moving with the ship. `default_camera`'s field of view is 0.5 rad
vertically; near 10 and far 100000 are fixed at startup. Once the eye dips within 20
of the water (`DAT_005bcd50`) it is held there for good, and the vertical spin stops.

The mouse (`FUN_004504d0`) is kept as fractions of the window, GLUT's buttons:

- Left drag (`FUN_0044dd20`): elevation and azimuth turn by −π times the movement. The
  rate of the last movement is kept (+0x34, +0x38); once the button is up the camera
  goes on turning at that rate (`FUN_0044de00`) until the next left press stops it
  (`FUN_0044d380`).
- Right drag zooms and middle drag pans, both as rates: each frame the distance grows
  by (pointer y − press y) × speed × dt, and the target moves by (−Δx, Δy, 0) × speed
  × dt in the camera's axes, Δ from the press point. The speed (+0x3c) is twice the
  farthest distance (`FUN_0044dcf0`): 20000 for the view, 10000 for the light.
- `L` hands the mouse to the light's orbit (`FUN_00450070`) and looks from it.
- dt is at least 0.01 s. The port measures a drag's rate over the frame [I: the
  program over the time between mouse messages]. The wheel, and Shift or Alt with the
  left button for pan and zoom, are the port's.

## Attacks and particles

- `UnderAttackCB` (F, `FUN_004201d0`): a far cannon sound; three demo seconds later a
  ball hits the hull (sound, debris, splinters) or the water beside it (sound,
  splash), half and half. The hull point lies between (±50, 15, −100) and
  (−60, 30, −370), which the program gives for both far corners (`FUN_00418260`).
- `ReturnFireCB` (f): cannon `pCube(10 + rand()%13)` fires: smoke along ±x, recoil
  roll, a near cannon sound.
- Particles (`FUN_004105b0`, `FUN_0040f4f0`): smoke damps exponentially, drifts with
  turbulence and wind; spray, splashes and debris fall under the scene's force.
  Point sprites become instanced quads (sizes capped at 63 px as on NV3x).

## Damage (`src/splinters.rs`)

`pirates.nma`'s six splinter meshes (`FUN_0042a120`) become cloths: a particle at
each vertex (positions ×2, inverse mass ½), a rod along every triangle edge. A hull hit
takes the first one at rest (`FUN_00429760`, `FUN_004294e0`): it is set at the hit
point, every third particle is pushed away from a point 5–10 below it, ±15 around,
with 60000 × (0.4 to 1) (`FUN_00428c20`); its damping becomes 0 and it steps once for
1/30 s. Each frame after (`FUN_004297c0`, real dt) the particles move by Verlet with
gravity −300 (`FUN_00428ac0`) and one pass over the rods (`FUN_00428980`), and the mesh
takes their positions (`FUN_00429370`). When every particle is below −200 it is at
rest again. Each mesh holds about 95 pieces, so a hit throws a burst of fragments
that fall back into the sea within six seconds or so.

## Spray (`src/spray.rs`)

37 polylines of five points on the hull (`FUN_0041d1c0`, points at `DAT_005b47ec`;
the program gives line 28 the same points as line 27). Each frame (`FUN_0041a1a0`)
each line's least rate wanders: `rate = noise(2·clock, 6.123·i) · rate + base` (base
45, 25 or 20 for the bow lines, 18 for the rest). `FUN_004166e0` measures how deep
each point is, finds the first segment the waterline crosses and emits there: rate
`max(|dir|·r²·0.005, 596)` with `r` the water's rise speed (at least the least rate),
speed `clamp(r·{0.5, 0.25}, 15, 50)` along the segment plus 30 forward, particles
spread between this emission and the last and along the water surface beside it,
jittered 7 and a tenth of the speed (`FUN_0040f4f0` case 1).

## Noise (`src/noise.rs`)

`NVNoise` (`FUN_00439ed0`) builds its tables with Numerical Recipes' `ran1` seeded with
1: 256 circle and sphere gradients and a shuffled permutation, and a fade table of
`(1 + x/29.146 + tanh(7x³ + 3x))/2` over x ∈ [−½, ½]. Octaves double the frequency and
halve the amplitude, the lattice shifted by 5 each. The smoke uses one octave of the 3D
noise; the spray rates three of the 2D noise.

## Inferences

- Mouse rates: measured per frame, not per mouse message.
- Menus: the main menu's pictures and buttons work; the slider panel (`dev_menu`)
  is not drawn, its keys are.

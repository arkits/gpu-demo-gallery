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
- Reflection: the camera mirrored in y = 0 draws `reflection.nma`'s 19 shapes with
  alpha 0.5 (`g_alphaBias`), lanterns 1.
- HDR: the main pass writes a brightness in alpha (`|c|² − 3` for the ship,
  `|c|² − 2` for water, `r²` for the sky). `blurxAlphaMul` (9 taps weighted by alpha)
  into ½ size, `blury` (5 taps) into ¼, `comp` screens ¾ of it over the scene.
- Slider callbacks (`FUN_00423830`): fog near/far `1 ∓ e^(−10v)`, lighting
  `v²·{6, 4, 4, 8}`, smoke size and grow ×100000, and so on.

## Camera (`FUN_0044db50`, `FUN_00417670`)

An orbit: distance 2000 (100–10000), elevation −0.05 (±π/4), azimuth −2.985, target
(0, 100, −200) moving with the ship. `default_camera`'s field of view is 0.5 rad
vertically; near 10 and far 100000 are fixed at startup. Once the eye dips within 20
of the water it is held there. Left drag turns, right drag and the wheel zoom [I: the
viewer's mouse scale].

## Attacks and particles

- `UnderAttackCB` (F, `FUN_004201d0`): a far cannon sound; three demo seconds later a
  ball hits the hull (sound, debris, a floating splinter) or the water beside it
  (sound, splash), half and half.
- `ReturnFireCB` (f): cannon `pCube(10 + rand()%13)` fires: smoke along ±x, recoil
  roll, a near cannon sound.
- Particles (`FUN_004105b0`, `FUN_0040f4f0`): smoke damps exponentially, drifts with
  Perlin turbulence and wind; spray, splashes and debris fall under the scene's force.
  Point sprites become instanced quads (sizes capped at 63 px as on NV3x).

## Inferences

- Smoke turbulence: Perlin fBm with 4 octaves; the original builds its permutation
  with `rand()` at startup and its octave count was not read.
- Spray: the original runs polylines along the waterline (`FUN_004166e0`); the port
  uses eight points a side with the same speed rule.
- Splinters ride the surface instead of the floater simulation of `FUN_004297c0`.
- `shipPlane`'s normal: the camera's level view direction.
- Cross cube faces: oriented as the usual NVIDIA vertical cross.
- Menus: the main menu's pictures and buttons work; the slider panel (`dev_menu`)
  is not drawn, its keys are.

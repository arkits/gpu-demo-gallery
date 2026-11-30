# How Supersonic Sled works

Notes from the decompiled `SupersonicSled.exe` (addresses are its virtual addresses) and
the demo's files, as used by this port. `[I]` marks what is inferred rather than read.

## Files

- `bin/args.txt` lists the scene files; the sled model is argument 35, then the
  background, interface and particle scenes. The supersample scene
  (`util/models/supersample.nma`) and `terrainTess` are added in code.
- Scenes are text `.nma` with identical binary `.nmb.gz` twins. Binary field ids are the
  per-type registration order (`_rea/sled/schema.json`). Paths are relative to `bin/` and
  case-insensitive.
- Merging (`0x420bf0`, `0x420740`): identical duplicates are dropped and passes of the
  same name append their shape lists. Names resolve within their own file first: several
  files define their own `g_TransformPool`.
- Shaders ship as `.bin`: `[u32 source length][u32 DXBC length]`, HLSL source, DXBC.
  The port translates DXBC (SM4/5) to WGSL; vertex inputs are named by the HLSL
  `a2vConnector` fields.
- Sliders: `models/basesliders_*.txt` set params as `owner/param v0 v1 v2 v3`;
  `DEMO_PARAMS` holds application tunables (sled, cameras, particles, sound).

## Rendering

- Supersampling (`0x425990`): the primary pass becomes `scenePass` into `bigRenderColor`
  and `bigRenderVel` with `bigRenderDepth`; `finalCompPass` writes `finalCompTarget`
  (sRGB); a new primary pass blits it. `depthResolvePass` moves in front of the particle
  passes; it writes view depth to `bigRenderFloatDepthTarget` for soft particles.
- Textures: "default" format means sRGB for colour and linear for L8 (`0x5a39d0`,
  `0x542b80`). TGA rows stay bottom-up (`0x6cd650`); cube crosses split per `0x6ce7b0`.
- Matrices go to constant buffers row-major. Maya cameras: vertical field of view
  2·atan(vertical aperture / 2 / (focal length · 0.03937)), right-handed, D3D depth.
- Built-in states (`0x5db200`): back-face culling, blending off, depth less with writes,
  linear clamped sampling. `MiscParam` kinds at `0x5cf0c0`.
- Colour correction (`COLOR_CORRECT_CB`) is computed from `DEMO_PARAMS` (`0x46f0e0`,
  `0x46f630`).
- Shadows (`0x424290`): the sun's orthographic shadow camera is fitted around one of four
  rigs: the pilot (`pilot:tp_Spine3`, radius 5), shack (50), bridge (350), arch (500).
- Shapes whose names contain `DoNotDraw` are skipped (`0x4282a0`).
- Built-in `_meshQuad` (`0x5de930`): corners (±1, ±1, 0), UVs 0..1, a 4-index strip.

## Sled

- PhysX 2.8.1, fixed step 1/120 s, gravity −9.81. The skids are held to the track by four
  point-on-line constraints along +z (`0x49b8c0`); the rails ignore the skids
  (`0x4ab9e0`).
- Controller: thrust ramps between low- and high-speed settings (`0x49ae80`), forces and
  drag at `0x497300`, brakes per skid. Thrust and drag push the engine actor (`+0x38`,
  `Mid_Engine`) as local smooth impulses (`0x692290`); thrust is scaled by
  min(1, t / 5)^2.5 with t the run clock (`+0x4f8`), which the first thrust press starts
  (`0x46ae30` → `0x466c20`). The engine lights 1.95–2.05 s after launch
  (`0x4a4f90`), driving `isEngineOn` for the flame cones.
- The pilot group is reparented to the seat (`0x4adf80`). Body clips follow the state
  machine at `0x4a9e00` (idle, brake release, launch, loops A and B with chance
  branches by speed); face clips are weighted by speed.
- The terrain heightfield: 10 × 40 tiles of 660 m from `UnifiedMainStrip.dds` (R32F),
  height = 1485·d^(1/2.2) − 1298.1.

## Breakable scenery

- The shack, bridge, rubble and arch are pre-broken PhysX actors (`enabled 0`, density 1).
  `shack_SimScene` and `rubble_SimScene` stay separate scenes, the others are merged
  (`0x421b40`). `0x4a6270` sorts the dynamic actors into the controller's lists by a
  case-insensitive substring test (`0x678c70`): `br_p:br:BridgeElement` / `Rubble`
  (`+0x364`), rubble-scene `Rubble` (`+0x37c`, linear damping 0.2), `bridge_track`
  (`+0x394`), `p_sk:shack:` (`+0x3c4`), `p_sk:Splinter` (`+0x3dc`), `arch:arch:slot`
  (`+0x3f4`), `arch:arch:arch` (`+0x40c`, sleep velocities 10), barrels, crates.
- `setEnabled` (`0x422c60`, applied in `0x691fb0`): off raises `NX_AF_DISABLE_COLLISION`
  and `NX_BF_KINEMATIC`; on clears both. Pieces stay where they are while disabled.
- `0x4a7770`, every frame (speed = |chassis velocity|, z = sled z, dt = frame time):
  - speed ≥ 600: bridge pieces with z − sled z < −25 are enabled with an impulse
    (±50 dt, ±50 dt, 10 · speed · dt) and a 20 % chance of bridge dust (`0x52b520`); the
    first one also shows the rubble shapes (`+0x3ac`) and plays the collapse sound at
    (0, −90, 6558) (`0x506a30`). Rubble: (±50 dt, (−0.2…1) · 50 dt, 2 · speed · dt).
    Track sections 50 m behind: (0, −200 dt, 0). Shack pieces 25–50 m behind:
    (±75 dt, (0…1) · 150 dt, 5 · speed · dt), 70 % shack dust (`0x52b3e0`).
  - speed > 750, 2600 < z < 6000, chance 0.4 dt a frame (`0x4a7610`): arch dust at
    every piece, 0.25 s later all arch pieces enabled with a force (±10000, 0, ±10000);
    for 15 s velocities are kept non-rising and under 50 m/s, then the pieces freeze.
  - speed > 400, 2000 < z < 11000, chance 0.8 dt ("Collapsing canyon"): the canyon wall
    rocks get (2r, −1000, 3r) and freeze after 30 s.
- Dust emitters are `NVParticleEmitter`s (`0x514240`) of styles 8–10 at the piece, from
  pools of `args.txt` size (emitters, particles each), at most that many alive per style
  (`0x515160`). Reset (`0x4a37d0`) disables every piece and clears the events.
- Debris chips (`DebrisSystem`, `0x4c6270`; kernels in `_rea/sled/ptx/2.ptx`): one system
  each for the bridge (`args.txt` 10000 chips; 50 × the eight track sections as 6 × 1 × 24
  boxes, then every rubble piece; centre (0, 0, 6578)), the arch (5000; the arch pieces as
  4 m boxes; centre (0, 0, 3700)) and the shack (5000; its pieces as 1 m boxes; centre
  (35, 0, 2590)), counts rounded down to 64. `<name>_debrisParams` sliders (`0x438540`):
  gravity (g, speed cap, damping, bounce mode), velocity, scale and reset variability,
  updateVariability (the track berm: half width, height), collisionParams (restitution,
  settle speed, bounce speed, ground offset), cullDistTime. Reset (`0x4cfa20`) puts every
  chip in its emitter's box with velocity noise; the first shack piece to go resets the
  shack chips with the sled's velocity as the emitters' second velocity and starts them
  (`0x4cf6c0`, `0x4cbe10`); the arch event and the bridge just start theirs (the bridge
  with time −1, which turns its time limit off). Each frame (`0x4d34e0`) a system past
  its time, or farther than the cull distance from the camera, drops every chip to the
  ground (`DebrisDrop_k`); otherwise `DebrisUpdate_k` moves them, bounces them off the
  height texture's normal (`g_groundTexRef`, linear, 1485 · d^(1/2.2) − 1298.1) and
  builds each chip's 3 × 4 matrix from 29 base and 31 post random rotations (`0x4cb7e0`).
  The shapes are drawn instanced from the matrix rows; reset hides them, start shows them.
- PhysX solver iterations are per actor and an island uses its largest; the arch, shack
  and rubble pieces have 1.
- The bridge has 131 fixed joints (108 between elements, 23 to the world) with PhysX
  break limits (`maxForce`/`maxTorque` 5000 to 140000); a joint goes once the force or
  torque over a step passes them (rapier's joint impulses / step here).
- The bridge demolition (`+0x4c4`; the B key, `0x46a040`, also switches to camera 5 and
  starts the bridge debris with a time limit): a blast centres on a random bridge
  element (one retry if it is already loose) moved to x = 0; elements and track sections
  within 1/8 of the bridge's length (z 6251.5 to 6858.7) and rubble within 0.175 are
  enabled and pushed away with d · min(s, s / (d² + 0.01)), s = 12000 (x × 1.1), 3000 and
  120000. Blasts repeat 0.1 s apart, seven in all, then every remaining piece drops
  (`0x497300`, `0x4ad250`). Each frame, loose elements and rubble above 25 m lose 5 % of a
  rising velocity (`0x4ad6a0`; the rubble loop reads heights from the element list).
- Each skid's constraint (`+0x184`) breaks past z = 11852.5 or over a fallen track
  section i (z 6251.5 + 75.9 i, 75.9 long). Ten seconds with all four broken set
  `+0x524`, as the "!" button does (`0x466b70`): the next controller update breaks every
  sled constraint but the skids' and the pilot's (`constraint_tp`) instead of its usual
  work. The button also starts fire on the engine and chassis and, above 200 m/s, sparks
  (`0x52b840`, styles 13 to 15, `args.txt` line 16).

## Cameras

- Presets and events from the model files; events fire when the sled passes a z
  position (`0x4063e0`). The navigator blends towards the target shot with
  α = min(1, speed·dt) (`0x402cf0`); orbit pitch and yaw around a look-at point at a
  distance. Follow targets: none, pilot, sled, sled offset.

## Particles

- `ParticleManagerSSS` (`0x524b90`) has 16 styles (names at `0x8f5ce8`: default,
  thrustSmoke, sledDust, impactDust, debrisDust, objectSteam, boosterSmoke, ejectSmoke,
  bridgeDust, shackDust, archDust, brakeSparks, thrustFire, exp_engine_fire,
  exp_engine_sparks, exp_chassis_fire). Each style's `ParticleParams/<style><Param>`
  sliders fill `g_Particle_CB` (`g_particleSelect` bits: VS_FireUV, VS_Spline, VS_XFlip,
  VS_TexRot, VS_VelStretch, VS_Shrink in x; PS_ParticleSmoke … PS_Sun_Lit in y;
  SelectTex in z) or the emitters (`0x5291b0`).
- Emitter record (144 bytes, CUDA constant `g_emitterData`, `0x51a040`): position,
  velocity, dimension, velocity at the previous and current frame with speed,
  variability, gravity/damping/max speed, start time, duration, output, life, size.
  `ParticleMgrUpdate_k` (`_rea/sled/ptx/3.ptx`) ages each slot, respawns it behind the
  emitter by the overshoot while the emitter runs, applies gravity, damping and the speed
  cap, and stores the squared distance to the eye for sorting.
- Thrust fire (`NVSplineParticleSystem`, `0x51c860`, `0x51cba0`): `dt · Output`
  particles a frame (stochastic rounding) on the 16 curves of
  `models/curves_thruster_fire.txt`, moved along their curve by age / life in the sled's
  frame. Brake sparks: four emitters on the skids (style 11), on while braking
  (`0x526d00`). Eject smoke: emitters at `s_p:SeatThrustPosL/R` (`0x52afa0`).
- Thrust smoke (`0x440840`, `0x4637f0`): a `Fluid2DSystem` (`0x4dd150`) of
  `numThrustSmokeParticles` (512) with a style-1 emitter supplying its size and life
  (`0x519360`), on a 128 × 128 stable-fluids grid (`0x4da730`, kernels in
  `_rea/sled/ptx/1.ptx`: advect, cuFFT diffuse/project, fixed dt 0.09) centred
  `Fluid_dataParams/offset` behind the chassis and shifted as it moves
  (`fluid_offsetVelocities_k`). The engine cone pushes the air back each frame (eight
  radius-1 splats, `0x4d9a60`); first thrust seeds 100 random splats (`0x4da5e0`). Past
  z = 200 m or 450 m/s the grid stops and particles fall under `smokeGravity`
  (`fluid_updateParticlesNoFluid_k`). Births need the sled reset more than 1.893 s ago
  (idle "off smoke") or thrust. Sled dust is the same with style 2, fixed velocities and
  `numSledDustParticles`, which `args.txt` sets to 0.
- Mesh sizes for skinning and blend shapes come from `MiscParam meshNumVerts`
  (`0x5cf0c0` case 0xc: n, 2n, 3n, 4n); with 0 the skin matrix triples and the pilot
  hazes out away from the origin.
- `Particles.vsh` draws `_meshQuad` instanced, reading position/size, velocity, random
  and style/distance/age/life buffers by instance id.

## Interface

- Menus loaded at start (`0x465940`): logo (corner 3), thrust, brakes, speedometer, time
  (2), replay, boosters, controls, cameras (1); sliders and info screens hidden. Corners
  (`0x4b6540`, y down): 0 upper left, 1 lower left, 2 upper right, 3 lower right, the
  root's position is the offset. Everything is scaled by min(1, max(0.25, width / 2558))
  (`0x4b5b70`, `setScale` `0x5f67d0`); `clipRect` roots fill the screen.
- Layout managers: dumb, corner (`0x5f1fc0`), horizontal stack (`0x5ef7d0`) in an
  auto-sized panel, advancing by width + padding.
- HUD updates: needle = speed (`0x4b6cb0`, `speedo_needle.vsh`), thrust pointer
  x + thrust · 376 / 31896 (`0x4bba60`), brakes pointer y + 268 · (1 + b / 1000) with the
  brake value b ramping to -1000 at -300/s (`0x4bbc30`, `0x497300`), time "%.2f" from
  z = 0.5 to the finish at z = 11276, disqualified past 11858.5 (`0x4b6a10`, `0x497300`).
  Buttons: three-state strips (`button_tex.psh`), the current camera highlighted
  (`0x4b6020`). Labels use the NVText font (`_NVText.tga`, cells (c − 1) / 16, `0x57e7c0`).

## Sound

FMOD with 3D inverse roll-off; volumes and distances from `Sound_dataParams` sliders.
The files are loaded at `0x507470`. Which loop plays when (idle, base, crackle, track,
wind, brakes, gear accents, sonic boom) is reconstructed from the names and the sled's
state [I].

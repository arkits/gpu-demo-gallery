# How Cascades works

Addresses are in `bin/cascades.exe` (NVIDIA Cascades 1.2, 2009 build; PE x86, image base
0x400000, sha256 `14e9dedabb1195fc…`), decompiled with REA 6.10.1 (Ghidra 12.2, all
13260 functions) and read function by function, with the disassembly where Ghidra lost
x87 arguments (0x417e30 allocates its frame with `alloca` and loses every argument).
Float constants are the program's own: doubles that were floats (`6.28000020980835`)
stay so. [I] marks inferences.

## Engine

NVIDIA's scene engine reads text scenes (`.nma`): `sceneBS.nma` lists the render passes
in the order they run, the rest hold shaders, shapes, transforms and constant buffers.
Matrices are row-major in memory with column vectors (translation in the fourth column);
shaders are compiled with `PACK_MATRIX_ROW_MAJOR`, so HLSL `mul(M, v)` is `M·v`.
MayaTransform composes `T·R·S` with `R = Rz·Ry·Rx` for order `xyz`; MayaJoint composes
`T·JO·R·RO·S` (0x51e340 chains five matrix nodes). The C runtime is MSVC's: `rand()` is
the 214013/2531011 generator, seeded with `timeGetTime()` at start (0x422610).

## The frame (0x41e4b0)

Timing (0x41d620): real dt clamped to [0.01, 0.5], smoothed 0.9/0.1 after frame 4;
animation dt is zero when frozen and a seventh in slow motion. The first frame makes a
random scene (or loads the preset `args.txt` names); frame 4 starts the autopilot. Then,
in order: the camera, the rock's slices (0x4058a0), help and about, the logo
(0x41d090), the dragonflies (0x417e30), the water (0x415c40), the vines (switched off),
the rainbow, and the render passes.

## Rock

- `args.txt`: grid 96 gives a 240-slice ring of marching cubes in 20 vertex buffers and
  288-slice volumes (field r16f, gradient and occlusion rgba8, three "floater" passes
  r8, wetness at half size).
- The field generator (0x4780a0) is ported bit for bit and checked against the
  executable run in Unicorn; so are the random lights (0x4239e0) and the pillar
  centres (0x478dd0).
- 0x4058a0 schedules slices around the camera: up to three thin slices a frame (one in
  slow motion, sixteen while the screen is black), field, occlusion and floaters a few
  slices ahead, marching cubes appending to the thick slice's buffer.
- Presets (`.roc`, 0x427e10): version, the 64 seeds of 0x41df10's random table, noise
  transforms, textures, lights, camera, octave and pre-warp transforms, the rock's
  parameters, waterfall emitters and the bug camera.

## Water

A 20000-particle stream-out system (`ParticleWater*.gsh`): emitters, falling and sliding
water, mist; ported to compute with an ordered compaction so particles keep their
stream-out order. Waterfalls come from clicks, presets and the autopilot (0x4157f0,
every lifetime/2.5 seconds); each lives 60 seconds and shares the emission
(`2.5/(n+1.5)`). Particles age a wetness volume that the rock shader reads.

Loudness (0x415c40's tail): every 0.36 s, or when the camera moves 0.4, the particles
are tallied into an 8×8×24 volume (0.01 each, `UpdateWaterReadbackVolPass`); 0.6 s later
it is read back and summed by distance, `0.11·v/(d^1.25+0.001)−0.001` and
`0.7·v/(d^2.6+0.001)−0.15` per cell, then square-rooted and blended over half a second
into the waterfall and splash volumes. The columns start at x = 0, not −1, in the
original; so do they here.

## Dragonflies (0x417e30, `src/fly.rs`, `src/bugs.rs`)

- The flock: 50 particles (`flockEmitter.gsh`, `flockUpdate.gsh`), each trying 100
  random directions ahead and steering away from the rock volume, towards one of two
  wandering goals. Ported to compute; 0x417e30 reads them back each frame, so it sees
  the previous update.
- Headings are the sum of the last fifteen velocities. Each fly's model matrix is
  (side, up, forward)·0.0018 at its position: a mirror, as in the original.
- The rig (`fly.nma`): no animation ever starts (nothing names `initAnim`), so joints
  keep their rest pose except fourteen that 0x417e30 turns from the time and the random
  table (tail, neck, legs). Skin matrices are each joint's world matrix times its
  inverse rest matrix [I: the file holds no bind poses and the meshes are in model
  space].
- Wings flap about their hinges (the controls' rotation pivots, then the mid-wing pivot)
  with `[[c, s], [s, −c]]`: another mirror, so wings and body face the same way after
  the model matrix. Ten flapping patterns are shared by the fifty flies.
- Culling against the frustum (0x416ef0) with a box of ±0.018, then three levels of
  detail by distance to points ahead of the eye; the bug camera moves before fly 0 is
  culled. Distances also give three buzz sums for the insect sounds, quieter when the
  water is loud.

## Camera

The navigator (0x540000–0x548000): drag turns with a spin that decays, right drag zooms,
middle drag pans. The autopilot drifts the yaw (0x415530), climbs at 0.055–0.085, picks
a distance near 2.15 every 30 s, and every two minutes fades out, makes a new scene (60%
a random preset) and fades back in.

## Slider panel (`s`, 0x402280)

One NVSlider per SliderCB constant (13): a stretched `sliderbar.tga`, a
`sliderbutton.tga` knob as tall as the bar and as wide as its aspect makes it (in
x fractions, so not square on screen), and `name = %1.3f` in bold Arial from
D3DX10 (0x487800: cell height `h·14/768 + 2` clamped to 10–16, width 6/14 of it).
Sliders sit at x 0.015 of the window, y from `0.98 − 14·0.021` in steps of 0.023,
0.23 × 0.021. [I] The label colour is white (the demo sets (1,1,1,1) on each slider)
and the knob follows the pointer centred.

## Port notes

- WebGPU cannot draw into a slice of a 3D texture through wgpu's web backend
  (`depthSlice` is dropped), so slices are drawn into a 2D texture and copied.
- Sixteen sampled textures per stage: the wetness volume is a storage buffer, filtered
  by hand.
- Wireframe (`w`, 0x40f630) has no line fill in WebGPU; edges are found from
  barycentrics.

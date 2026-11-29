# How Stone Giant works

Addresses are in `exe/stone_giant.exe` (Stone Giant tech demo, BitSquid engine, 2010;
PE x86, image base 0x400000, sha256 `9d20dff068b25c61…`), decompiled with REA 6.10.1
(Ghidra 12.2, all 9288 functions) and read function by function. The animation job
runs in `job_animation_player_win32_dev.dll`, decompiled the same way. The Lua 5.1
scripts are compiled bytecode in the bundles; unluac turns them back into source.
[I] marks inferences.

## Bundles

`bundle/<hash>` are uncompressed BitSquid bundles: a u32 count, count × (type, name)
pairs of 64-bit hashes, then per resource its type, name, a variant count, (language,
size) pairs and the variants' bytes. Names and types are MurmurHash64A of the path
(`units/giant/giant`) and the type (`unit`); 32-bit ids inside resources are the upper
half of the same hash. Configuration (`core/rendering/renderer`, unit data) is binary
SJSON. The port indexes every language-0 variant by (type, name), `src/res/bundle.rs`.

| Type | Reader | Notes |
|---|---|---|
| shader_library | `res/shaderlib.rs` | version 12: templates (layers, constant buffer layouts, bindings), one program per template layer, each with six stages (VS, DS, HS, GS, PS, CS in that order) of DXBC, render states and samplers; shaders map contexts to passes with conditions (`feature_level = DX11_0`) |
| unit | `res/unit.rs` | version 60: scene graph, meshes (vertex streams with D3D semantics, 16-bit indices, batches), skins, mesh instances (name, node, mesh + 1, skin reference, flags), actors, lights, cameras, unit data |
| material | `res/material.rs` | version 4: shader name hash, texture slots, variables (offset into a value block) |
| texture | `gpu/dds.rs` | DDS: DXT1/5, ATI2 (BC5), BGRA8, RGBA16F, cube maps |
| animation | `anim.rs` | header (bones, length), keys interleaved in time order: packed (3 × u16 position in ±10, smallest-three 10-bit quaternion) or unpacked; Catmull-Rom between four keys |
| state_machine | `anim.rs` | layers → states (animation, loop, transitions on events with blend times, markers at times) |
| particles | `particles.rs` | the particle VM: clouds with channel layouts, initializer and simulator op lists, visualizers writing billboard vertices |
| 2a8f7ca42287a45f | `camanim.rs` | the cinematic camera's animation: named bones with position, rotation (nlerp, shortest arc) and scalar (field of view) keys; a position step of a unit or more is a cut |
| wav | `audio.rs` | 28-byte header (size, data size, WAVEFORMAT), 16-bit PCM |
| font | `res/font.rs` | size, line height, base, atlas size, glyphs (code, atlas rectangle, offsets, advance) |
| physics (NXS MESH) | `physics.rs` | PhysX 2.x cooked triangle meshes of the level's static actors |

## Shaders

The shader libraries hold compiled DXBC (SM 5.0). `src/shader/dxbc.rs` parses the
chunks (RDEF, ISGN, OSGN/OSG5, PCSG, SHEX) and `src/shader/wgsl.rs` translates each
stage to WGSL when a program is first used: registers become `vec4<f32>` with bitcasts
for integer operations, constant buffers are uniform blocks laid out as RDEF says,
varyings are linked by semantic. Matrices are `column_major` in HLSL, so the engine's
row-vector matrices upload as they are (glam's column-major matrices transposed).
`tests/shaders.rs` translates all 1012 stages and validates them with naga.

Direct3D 11 tessellation has no WebGPU equivalent, so a tessellated draw runs as
compute: the vertex shader writes control points to a buffer, the hull shader's
control-point and fork phases run per patch and write tessellation factors, and
`render/tess.wgsl` is the reference tessellator (Microsoft's, triangle domain,
fractional-odd partitioning, max factor 16, 16.16 fixed point) generating domain
points and triangles for an indirect draw; the domain shader runs as the vertex
shader over those points. `g_tessellation` (F2) zeroes the factors.

Render state ids are the engine's (0 fill mode, 1 cull mode, 2 front counter-clockwise,
10–12 depth, 13–24 stencil, 30+ blend per target, 94+ write masks), values are D3D11
enums. D3D's clockwise front faces become wgpu's `FrontFace::Ccw` because the y axis
flips between the two clip spaces.

## The frame

The `renderer` config lists layers; `render/frame.rs` runs them in order with their
resource generators:

1. `gbuffer`: albedo, normal, light accumulation (emissive) and depth packed in RGBA8
   (`clip_w / far`). Items sort front to back.
2. `deferred_shading` (0x4bc0a0): global lighting as a fullscreen pass, then each light
   as its proxy mesh (`core/rendering/light_proxies`): omni lights a sphere scaled
   2 × falloff end, spot lights a cone scaled (2 × falloff × tan(angle/2), falloff,
   same); the shaders get `light_color`, `falloff_end`, `spot_angle_end` = 1 −
   cos(angle/2).
   Lights whose flag bit 0 is set (two spots in the cave, the giant's crystal torch)
   cast shadows (0x4c07e0): the meshes with instance flag bit 1 (`cast_shadows`; the
   torch, the grass and the cave shell lack it) are drawn with their `shadow_caster`
   context, untessellated (depth bias 128, slope 1), from the light (the engine culls
   them to the light's frustum first; the port draws them all, with the same result):
   near 0.1, far the falloff end. A spot uses its angle as the field of view into the
   2048² `shadow_map`, and its shader gets `world_to_shadow_map` (clip to texture
   space); an omni light renders the six faces of `shadow_map_cube` with D3D's face
   axes (the table at 0xfe5748) and gets `light_vector_to_shadow_map` = (f/(f−0.1),
   −0.1·f/(f−0.1), 0.1). The light then draws with its shader's `:SHADOW_MAPPING`
   variant, before the next light reuses the map.
3. `skydome`, `tone_mapping` (Hable's filmic curve, exposure 1.25, bloom 1.7),
   `fog_apply`.
4. `post_processing`: a bloom chain through ¼, 1/16, 1/64 and 1/256 targets; depth of
   field from the `dof_near`/`dof_far` materials whose `near`, `far` and `amount` the
   cinematic camera sets every frame.
5. `wireframe` and `transparent` (particles, sorted back to front).

The screen gui draws last: logos, the fade to black and text.

## Scripts

`boot.lua` loads the packages and runs a state manager; `src/game.rs` follows the
scripts state by state.

- Load0–Load3: the disclaimer, BitSquid and Fatshark logos with their fades (the
  scripts clamp dt to 0.01, so below 100 frames a second the loading screens last
  longer than their nominal 16 s, as in the original), the spinning loading crystal, then the level.
- Idle: a free-flight camera (mouse turns, WASD QE move, the wheel sets the speed),
  drones idling around the giant, `Enter` starts the benchmark.
- Play: the camera animation drives the view and the depth of field; the cinematic
  units' state machines fire markers (`cb_spawn_mass_drones_path_N`, `cb_hammer_impact_ground`,
  `cb_crystal_smoke`, `cb_cinematic_end`) that the scripts' callbacks answer by
  spawning drones, particle effects and sounds. Drones fly along paths and swarm with
  a broadphase of radius 1.5, ray casting against the level to stay off the ground.
- The statistics manager averages 1/dt over a run; F4 shows the frame rate and the
  averages of the last five runs.

Keys from `boot.lua`: Space toggles the mouse focus, F1 swaps every displacement
shader for its `:WIREFRAME` variant (whose template adds a second program in the
`wireframe` layer with fill mode wireframe), F2 sets `g_tessellation`, F3 sets the
render setting `nv_dof`.

## Sound

XAudio2 with X3DAudio (0x4a6150, 0x4bf470). A voice plays at gain 1; the fourth
argument of `World.play_sound` is the emitter's CurveDistanceScaler (default 50), the
fifth makes it positional. The volume curve (0x57e7a0) falls linearly from 1 at the
emitter to 0 at the scaler's distance, panned by azimuth around the listener that the
scripts set from the camera. The port computes these gains every frame
(`audio.rs`); a reverb submix (I3DL2 preset) is not ported.

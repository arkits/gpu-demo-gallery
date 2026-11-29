# Human Head engine notes

From static analysis of `bin/HumanHead.exe` (1,363,968 bytes, SHA-256
`892140dca57baef896795d7553689cffa85e5cc59eaf9a73f56d76ce11ab29dd`; NVDemoView, PDB
`NVDemoView.pdb`; OpenGL, GLUT, Cg 1.6.0011, OpenEXR, FMOD) with REA (`npx -y rea-agents@6.10.1
decompile-all --provider ghidra`, 5,809 functions), Capstone disassembly where Ghidra lost x87
arguments, and Unicorn runs of single functions to read their results. Installer
`nzd_HumanHeadSetup.exe`, SHA-256 `bb28a30e9e79734c3ff0cea2e4fee77e0be3622d4139ac8e90e67b189c2cc3d8`.
The program was not run. Addresses are of HumanHead.exe. [I] marks inference.

## Files

`bin/args.txt`: the scene `../models/skin1.nmb`, the geometry `../models/geo_skin1.nmb` (the
file is `geo_Skin1.nmb`), the menus `../models/menu.nma`, a 1920 × 1200 window, 32/24/0 bits, 1
sample, full screen. `0x40bd70` writes `displayArgs.txt`: the scene renders at 2304 × 1440 (`0x411ce0`
gives the bigRender targets that size) and is filtered down by the final pass. `slider_params.txt`
holds the tuned parameters; `0x416710` loads it after the scene, `owner/param_c value` a line.

## Scene files

The binary node format is Gas Station's (`crates/nv-scene`): a kind id, fields by registration
index, `-3` name, `-4` end. Kinds and field order come from the registration code (`call 0x403200`
for the name, `call 0x4186f0` with the kind, `call 0x433b40` for a field); `tools/schema_rs.py`
writes the table, with types fitted so that both files read to their last byte. Scene (kind 1):
backgrounds, lights, cameras, shaders, textures, renderParams, renderSettings, renderPasses,
transforms, shapes, geometries, animations, menus, deformers, constantBuffers (`0x44cc40`).
`SamplerState.borderColor` is four floats. `menu.nma` is the text form; words are enums:
profile (`0x4ff210`: vs_4_0 5, ps_4_0 17), corner (`0x5020f0`: upper_left 0, lower_left 1,
upper_right 2, lower_right 3), texture format (`0x500470`: bgra 3, depth32 24, float4_16 28,
float4_32 32, default 33). Value tables are `{int; std::string}` pairs.

## Programs

Every program is compiled at start with `cgGLGetLatestProfile` of its stage (`0x496290`,
`0x4975a0`); on the GeForce 8800 that is gp4vp and gp4fp. `tools/hh_compile.py` runs the shipped
`cg.dll` under Unicorn the same way, so `data/asm/` holds the NV_gpu_program4 listings the driver
got. `crates/gp4` translates them: `c[n]` is `program.local[n]`, attribute n location n,
`result.texcoord[n]` location n; `TXP … SHADOW2D` is a depth comparison (LEQUAL, linear, i.e.
2 × 2 PCF on that hardware); `IF`/`ENDIF` blocks are predicated. Registers are typeless in gp4;
the only integer use (`TRUNC.U` of a compare, read by `I2F` or for the condition code) is checked.
Built-in programs (`0x45ef40`…) load as `shaders/<name>.vp40|fp40`.

Parameters (`0x49ae60`): a struct uniform is a constant buffer of its name (`s_shaderParams`,
`shapeParams`); loose uniforms named `s_*` belong to `s_shaderParams` (`0x49ab50`), the rest to
`_shapeParams` (`0x49aca0`). Scene ConstantBuffers set their members by name, shader lists first,
then the shape's. TransformParam `map` (`0x429390`) is Gas Station's table (4 VP, 5 W·VP, 7 M,
9 VP·M; W `0x496710` scales x, y, z by ½ and adds ½); a renderPass names whose camera to use.
MiscParam 4 is the camera's world position (`0x42c780`); LightParam 0 colour·intensity, 1 world
position (`0x42d430`).

## Passes

Scene order, skipping `active 0` (lightDistancePass, sceneShadowPass1): two 2048² shadow
maps, the texture-space light (2048², BGRA8: the light is clamped to 0–1 here), five blurs in
x and y (stretched by `FaceStretchXY.tga`; `slider_params.txt` sets their scales 2, 3.39, 5.61,
10.86, 21.16), the head and lashes at the rendered resolution into RGBA16F with 4 samples,
three bloom passes and the final composite to the window. A pass's viewport is its depth target,
else its first colour target, else the window (`0x4579e0`); cameras with
`useScreenAspectRatio` take its aspect. Keys 0–5 (`0x411eb0`) put finalComp1 on bigRender or
finalComp2 on textureLightBlur0–4 into the final pass.

The background (`0x486370`) is a cube of ±1 around the eye (indices at `0x50e2e0`) drawn with
VP·M of `BackgroundTransform`; the camera's near plane is 10, so it is clipped away.

## Images

`0x4a6ea0` by extension: TGA (types 2 and 10) kept bottom row first (`0x4a73f0` flips top-first
files), OpenEXR through `RgbaInputFile` turned bottom row first (`0x4a66f0`, `0x4a54f0`), DDS
as stored (`0x4a6d30`). Cube crosses (`0x43b300`): flipped back, mirrored (`0x4a55a0`), cut by
`0x4a5e70`/`0x4a6340` (mapping read by running them on a coded image; `tests/decoded.rs`), uploaded
+X +Y +Z −X −Y −Z (`0x4a3c60`), GL_GENERATE_MIPMAP for missing levels.

## The demo

Navigators (`0x413080`): the camera's NVMayaNavigator (`0x41bb30`: turn −1.4π per window,
scale 50, pan 3.1, dolly 3.3, distance 0–1e9, pitch ±π/2; `0x424030` drags; `0x4233f0` sets
`mainCam` to rotation (pitch, yaw, 0) at look-at + R·(0, 0, distance)), and NVEugNavigators for
`rotateHead`, `rotatePointLight0`, `rotatePoint2` (`0x402490`: rotation x += 2·dy, y += 2·dx).

Each frame (`0x40ed90`) the clock gains 0.033; with the spin on, the angle gains 0.033·speed
and `0x40ebd0` puts it into the head's (mode 0), the camera's (1) or light 1's (2) y rotation.
After 60 s, `0x40dca0` applies preset `rand() % 6` (never seeded). Presets (`0x40ce50`…`0x40da30`,
values from the disassembly): spin speed, mode and angle; camera distance, pitch, yaw, look-at;
head and light rotations; light colours; ambient (s_envAmount = 0.2·v, `0x40ca10`); background
colorScale (`0x40cb20`); waxiness ½; chrome 0.

Callbacks (`0x40e520`): presets; mouse control (`0x40ddf0`…: that button on, the others off);
waxy (`0x40cd20`: below ½ s_nonBlur goes from its tuned value to 5, above ½ s_blur32 does;
checked by running it), ambient (`0x40ca70`), background (`0x40ccd0`), chrome (`0x40c970`),
bump (`0x40c9a0`); help shows the help box with the button (`0x40dd20`; it starts hidden);
quit. Sliders run 0–1 (NVSlider `0x4422e0`).

Menus (`0x4404f0`, `0x4405a0`, `0x441750`, `0x440a50`): see `src/ui.rs`.

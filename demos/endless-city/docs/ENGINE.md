# Engine and comparison

Endless City assembles towers, floating machinery, and neighborhoods by evaluating productions from the shipped L-system. Text NMA supplies the rules, meshes referenced by each shape, and attachment points. The binary NMB streams include 107 part vertex sets and six background sets. Their filenames end in `.gz`, but the extracted payloads start with an NVScene header. The content preparation script extracts selected NPK members, resolves their original archive compression, and prepares GPU textures. The normal and vector-displacement sets have 92 layers each. Their DDS payloads carry authored BC1 and BC3 mip chains, respectively. The browser can begin rendering from the 256-pixel mip tails and then upload the larger levels. The installer’s TGA row order and cube face transforms are reproduced during content preparation.

The grammar evaluator uses the original per-district seed offsets, branch-local random state, placement order, transform stack, material defaults, and shape transforms. The renderer fills the original five-by-five district window at startup and streams new districts as the camera moves.

The tessellation compute shader calculates the original screen-space edge factors, applies the authored factor for each shape, and partitions triangles using Direct3D fractional-odd spacing. The vertex shader applies the original object-space displacement and floater animation. Bounded batches keep the generated vertices within the storage buffer limits on native and WebGPU. A batch that would exceed the limit uses a reduced factor.

The compute shader writes each domain point of a patch once and the triangles as indices into them, so the domain shader runs once for a point shared by several triangles. Wireframe needs to know which corner of its triangle a vertex is, so it reads the same two buffers with every corner as its own vertex. Before any of that, the CPU sorts the placements of the tessellated parts by their bounding spheres. Those past a side of the screen (or nearer than the near plane) are left out, as the hull shader would drop or hide every one of their patches. Those wholly on the screen and far enough for no edge factor to reach 1 are drawn as their own triangles with each corner displaced, which is what tessellation at factor 1 produces. Only the rest go through the compute shader: about a sixth of the patches in a typical view.

The G-buffer stores material response, normals, and depth. Ambient occlusion uses 16 rays per half-resolution pixel from the authored kernel and two depth-aware blur passes. The deferred shaders apply the original material sliders, atlas, speckle texture, sky cubemaps, local light parameters, and beam noise texture. The sun shadow camera follows the original: a 4096-texel orthographic cube sized to 1.5 times the largest L-system extent, centered on the ground point 100 units ahead of the eye, and with its light-space position floored to whole texels. The directional light filters it with 16 Poisson taps and fades it toward the edges of the volume. Point lights test sphere depth against the scene, and point sprites use four depth samples for partial occlusion before compositing. The postprocess applies FXAA, distance blur, vignette, and grain. The NVIDIA logo slides in from the bottom-right corner at 0.75 scale once the city is ready. The flight hint slides up from the bottom edge while flying. Both faders run at 3 per second.

Flight follows `NVFlightNavigator` with the `NVFlightNavigatorParams` from `basesliders_demo_params.txt`. Forward, strafe, and climb speeds accelerate, cap, and decay. Pointer motion feeds decaying turn rates, and turning banks the camera. The flight pitch and the look pitch spring toward height-dependent targets, and height is held between 10 and 250. Wind adds a small bob and roll. Shift multiplies speeds by eight. The original flight camera has no collision tests.

Traffic follows the original spline flock: 400 cars plus the autocam spline. Each car rides its own uniform cubic B-spline. Each frame up to 100 candidate steps are queued from random rays. Each ray is bent toward a target up to 500 units ahead of the camera, and its turn widens after every blocked attempt. The segment to each candidate is tested against the world boxes of the loaded parts. The next frame keeps the first clear step, and backs the path up when every candidate is blocked. Points the car has passed are trimmed. Paths stay between 10 and the camera height plus 135. A car that falls behind the camera respawns 250 to 750 units ahead. `g_splineSpacingMult 40 40 40` in `startup.txt` does not parse in the original, so the 36, 12, 36 spacing stands. Entering or leaving the autopilot fades to black over half a second, switches, and fades back. Orbit and flight switch to each other immediately. When the autopilot engages, the autocam spline restarts from the current camera pose. The autopilot then rides that spline, which never respawns, at 40 units per second between heights 10 and 65. Each spline's generator follows the original LCG. Its seed comes from the C runtime `rand()` in creation order.

Both players share the navigation, soundtrack, and proximity-weighted car and building ambience. The corner display reports frame cadence, mean frame time, submitted scene triangles including generated tessellation, and active light entries. Scene triangle counts exclude shadow, lighting, and postprocessing passes.

## REA evidence

Analysis used REA 6.10.1 with Ghidra 12.2. The official package exposes the `rea` executable through `npx -y rea-agents@6.10.1`. The table uses addresses from the extracted 32-bit player unless marked as x64.

```sh
npx -y rea-agents@6.10.1 analyze /path/to/bin/EndlessCity.exe --provider ghidra
npx -y rea-agents@6.10.1 decompile-all /path/to/bin/EndlessCity.exe --provider ghidra --output /path/to/analysis
```

| Address | Recovered behavior |
| --- | --- |
| `0x63f68a`, `0x63bab0`, `0x682980` | NPK member decoding before zlib inflation |
| `0x6442b0`, `0x51e910`, `0x645430`, `0x4df1c0` | TGA row order, cube cross slicing, and Direct3D face order |
| `0x6397c0`, `0x6397f0`, `0x6de930`, `0x45f9e0` | Random state, bounded selection, branch seed mixing, and branch restoration |
| `0x6fd640`, `0x140002f30` (x64) | District generation and the placement grid |
| `0x14036cac0`, `0x14037bf90` (x64) | Emitted instance matrices and local shape transforms |
| `0x6e5360`, `0x6de890`, `0x6e5f10` | Production depth, local evaluation limits, and level-aware rules |
| `0x6e6460`, `0x6e9700`, `0x6df720` | Box and rotation placement, and attachment transforms |
| `0x6eb100`, `0x6e0130`, `0x6dec60`, `0x6deb00`, `0x6397f0`, `0x639850` | Work-stack evaluation, frame push and pop, pending transform records, and bounded random draws |
| `0x14039f550`, `0x1403a44f0`, `0x140033b30`, `0x1403a14b0` (x64) | Display configuration, the default sample count of 1, and the `NO_MSAA` shader define |
| `0x703b10` | Music and traffic sound loading |
| `0x140387cb0`, `0x140388b00`, `0x140029610` (x64) | Sun shadow volume size, per-frame texel snapping, and the shadow camera orienter |
| `0x1401f4ad0`, `0x1401f66a0`, `0x1401f7080`, `0x1401f6f90`, `0x14037ec20` (x64) | Flight navigator update, camera transform and wind, keys, pointer turn rates, and the orbit-to-flight handoff |
| `0x14035e710`, `0x1403597b0`, `0x14035bb00`, `0x14035ab10`, `0x140358d20`, `0x1403583c0`, `0x1402b2160` (x64) | Traffic flock update, candidate search, path extension and backtracking, trimming, car motion, respawn, and B-spline evaluation |
| `0x140385850`, `0x1403886e0`, `0x140386960`, `0x14035e1c0`, `0x140348fc0` (x64) | Autopilot request, navigation fade callback, autocam restart at the camera pose, and fader timing |
| `0x14036cac0`, `0x140093900`, `0x1400933b0` (x64) | Instance matrix assembly from transform records, cached inverses, and collision bounds |
| `0x14037fee0`, `0x14037d980`, `0x140385490`, `0x140382d80` (x64) | Logo and flight hint placement and their faders |
| `0x70a040`, `0x707e10`, `0x6f0900` | Startup scripts, navigators, and the original default camera pose |

## Parity status

The original ran under CrossOver after a local compatibility adjustment to its adapter check and a CUDA import shim. The startup camera pose and all 40,555 traced grammar operations, random states, and material IDs in district (0, 0) match the original. Against instance matrices captured from the original over the startup 5-by-5 block window, all 99,696 distinct reference instances appear in the port, and all 99,824 port instances (128 of them exact duplicates) match a reference matrix and material to within 0.01. Two evaluator details account for the last differences. First, each `[` frame holds a single pending transform record: a transform, inverse, attachment transform or reset op replaces it instead of composing with it, so `225Y [ ... ] !180X` keeps only the inverse and a transform picked by `randomButSafeTransform` is replaced by a following `short`. Second, a count or level range draws `min + rand(max - min)` without checking the order, so RotationPlacer `count 6 maxCount 4` draws over the wrapped range, consumes a random value, and places 6 or 7 copies. The original runs without MSAA: `displayArgs.txt` sets the window and render sizes but never the sample count, which stays at 1, so the shaders build with `NO_MSAA`. FXAA in `pp.psh` provides all antialiasing, and the port's FXAA, sun lighting and Poisson shadow filter follow `fxaa.xsh`, `dirlight.psh` and `shadows.xsh` term for term. Remaining frame differences come from the Wine and Metal rasterizer. Stereo output uses NVIDIA 3D Vision through NVAPI and is not reproduced. Motion blur follows `pp.psh`: each pixel is reprojected with the previous frame's view-projection, `velocityScale` 0.4 from `post_startup.txt`, and up to `numMotionBlurTaps` 16 taps capped at `maxBlur` 0.032.

[Microsoft tessellation stages](https://learn.microsoft.com/en-us/windows/win32/direct3d11/direct3d-11-advanced-stages-tessellation) · [Microsoft reference tessellator in Mesa](https://chromium.googlesource.com/chromiumos/third_party/mesa/+/a11d1bd247df18057ecb9945e01bf39ff85d8d9d/src/gallium/auxiliary/tessellator/tessellator.cpp) · [Tessellator license](TESSELLATOR-LICENSE.txt)

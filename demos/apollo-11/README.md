# Apollo 11

A port of NVIDIA's "Apollo 11" demo (2014) to current systems: browsers with WebGPU,
macOS and Windows. Written in Rust with wgpu. NVIDIA built it in Unreal Engine 4 with
VXGI, its voxel global illumination, for the GeForce GTX 980 launch, to show how
sunlight bounced off the lunar surface lit Buzz Aldrin in the lander's shadow in the
famous Apollo 11 photograph. The port plays the demo's opening camera sequence: the
lander on the Moon, seen from seven cameras over 52 seconds, looping.

It reads the demo's own cooked content from `Lunar-WindowsNoEditor.pak` (levels,
static meshes, skeletons, textures, materials, Matinee sequences, post-process volumes)
and renders it the way the demo's UE4 build (`Lunar.exe`) does, with the original
shaders: every material's cooked DXBC and the engine's global shaders
(`GlobalShaderCache-PCD3D_SM5.bin`) are translated to WGSL when they load, and bound
through the shader parameter maps recovered from the executable. The deferred renderer
follows `FDeferredShadingSceneRenderer::Render` for this content: G-buffer base pass,
cascaded shadow maps for the sun with the engine's split, texel-snapping and depth-bias
rules, the deferred light pass, the colour-grading LUT blend and the tonemapper with
the level's post-process volumes (film curve, vignette, grain, the lunar LUT).
Temporal AA (two jittered samples, camera-motion reprojection), the histogram eye
adaptation, the five-stage bloom, the lens flares (bokeh-sprite lens blur and the
eight tinted ghosts), the camera motion blur (half-resolution setup, soft-edge
velocity, the quality-4 gather, recombine) and the scene colour fringe after the
tonemapper run as the executable sets them up, with their constants (Gaussian kernels, TAA filter weights,
camera motion, exposure parameters, flare tints, motion blur scales normalized to
30 Hz, fringe UV scales and saturation matrix) computed the same way. The Matinee
cameras move slowly enough that the motion blur stays under its 2-pixel threshold
for most of the sequence, as in the original.
Tessellated materials (the lander's foil, the suits) run their hull and domain
shaders too: WebGPU has no tessellation stage, so the vertex and hull shaders run as
compute passes and D3D11's fixed-function tessellator is reimplemented in a compute
shader (from the [Stone Giant](../stone-giant) port), with UE4's 12-control-point
PN-AEN patches.
The scattered rocks draw through FInstancedStaticMeshVertexFactory with the cooked
per-instance stream, and the bootprints as deferred decals over the G-buffer
(DBM_Translucent with normals, as the executable sets the blend state).

Play it: https://apollo-11-port.pages.dev

The demo's files are NVIDIA's and are not in this repository; the deployment serves
them. Unpack the installer (`Setup-Apollo-11-(1.05).exe`, with `innoextract`) and put
the folder holding `Lunar/` and `Engine/` in `data/`.

    scripts/dev.sh run       native player
    scripts/dev.sh web       browser version at http://127.0.0.1:8080/
    scripts/dev.sh shot T    render the sequence T seconds in to a PNG
    scripts/dev.sh webtest   drive the browser version in headless Chrome

| Input | Action |
|---|---|
| Space | Pause |
| M (page) | Mute |
| F11 (native), F or the Full screen button (page) | Full screen |
| Q (native) | Quit |

Not ported yet, so frames differ from the original:

- VXGI (the bounce light that is the demo's subject). The scene is lit by the sun
  alone.
- Screen-space ambient occlusion (r.AmbientOcclusionLevels 3, intensity 0.4). In
  the original it only darkens light that comes before the deferred lights (the base
  pass's own output, which is black here, and the indirect light), so it changes
  nothing until VXGI is in.
- The interface and everything the Blueprints drive: illumination modes, the Neil
  Armstrong toggle, the inspection camera and highlight shots, the easter egg level.
  The Blueprints are Kismet bytecode; the port does not yet run it.
- The easter egg's aliens and monolith stay hidden, as their Blueprints' BeginPlay
  leaves them until the egg is found.

The sky sphere draws its stars (the Stars_lat_long cube map times 0.0015, emissive),
which at the lunar surface's exposure stay below one 8-bit step: the sky is black, as
in the Apollo photographs.

The level's post-process volume sets the light propagation volume's intensity, the
screen-space reflection intensity and the depth of field scale to 0, so the original
runs none of those either.

The landing radio recording the level's AmbientSound starts with the level plays
alongside (Ogg Vorbis from the cooked SoundWave; rodio natively, Web Audio in the
browser).

The camera sequence (MatineeActor_1: director cuts, move tracks with UE4's auto-clamped
curve tangents, fades) runs as in the original; cameras keep their class default 90°
field of view and 16:9 constrained aspect ratio, so other window shapes are
letterboxed.

How the original's files and renderer work: [docs/ENGINE.md](docs/ENGINE.md).

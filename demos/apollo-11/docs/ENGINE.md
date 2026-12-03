# How the Apollo 11 demo works

Notes on the original's files and renderer, as the port reads them. Hex addresses are
functions and tables in `Lunar.exe` (64-bit), as its decompilation labels them. The engine is an NVIDIA GIWorks branch of Unreal Engine 4 from mid-2014
(between 4.2 and 4.3).

## Content

- **Pak** (`Lunar-WindowsNoEditor.pak`): version 2, 44-byte footer (magic 0x5A6F12E1,
  version, index offset, size, SHA-1). Entries are stored uncompressed; each has a
  52-byte header before its data.
- **Packages** are unversioned cooked packages (legacy version -3): names are bare
  FStrings, imports 28 bytes, exports 64 bytes. ArrayProperty tags carry the inner
  type's FName. Every export is its tagged properties, `None`, and a u32 "has GUID"
  flag (+16 bytes); class default objects have no flag. Bulk data with flag bit 1 lies
  at the package's bulk start plus its offset.
- **Textures**: two strip-flag bytes, u32 cooked, then per platform format the format
  FName, a skip offset, SizeX, SizeY, slices, the pixel format string, the first mip
  and the mips (u32 cooked, bulk data, width, height). DXT1/5, BC5, G8, B8G8R8A8 and
  FloatRGBA occur.
- **Static meshes**: strip flags, cooked, BodySetup, NavCollision, lighting GUID,
  sockets, one LOD (sections of 28 bytes, max deviation, position buffer, vertex
  buffer with packed tangents and half or float UVs, colour buffer), four index
  buffers (index, depth-only, an unused one, PN-AEN adjacency at 12 indices per
  triangle), bounds.
- **Skeletal meshes** are only used as placement skeletons: after the strip flags,
  bounds and materials (object + shadow flag), FReferenceSkeleton holds the bones
  (FName, parent) and the reference pose (40-byte FTransforms). The lander's descent
  stage and two highlight cameras are attached to bones of these skeletons.
- **Materials** carry an inline shader map: the shader map id, platform, friendly name,
  the uniform expression set (vector, scalar, 2D texture and cube expression trees,
  parameter collections, per-frame expressions), the material shaders and per vertex
  factory mesh shaders. Each shader record starts with its parameter bindings (the
  material uniform buffer slot, then texture and sampler slots per expression) before
  the DXBC. The material uniform buffer is one float4 per vector expression, then the
  scalars packed four to a float4. The cooked DXBC has its RDEF chunk stripped, so the
  bindings come only from these records.
- **The texture list** a material's `Texture(i)` expressions index is rebuilt as the
  cooker builds it (0xb7dc20): walk `Expressions`, a function call adds the textures of
  its function and that function's dependencies (post-order), other expressions add
  their texture, without duplicates; a TextureObject with none uses
  `/Engine/EngineResources/DefaultTexture`.
- **Global shaders**: `GlobalShaderCache-PCD3D_SM5.bin` is `BMSG`, a count, then per
  shader the type name, an end offset and the record. 556 shaders. Their parameter
  order and names are not in the file: the port recovers them per shader type from
  the executable (registration, then the serialization constructor and the virtual
  `Serialize`, with names from the constructor's `Bind` calls).
- **Uniform buffer layouts** (View 1728 bytes, including NVIDIA's
  `PolarizingFilterWeight`; Primitive 256; DeferredLight 96) come from the struct
  registrations in the executable.

## A frame

`FDeferredShadingSceneRenderer::Render` with this content's settings:

1. Base pass into six render targets: GBufferA (RGB10A2 normal), GBufferB, GBufferC
   (sRGB base colour), GBufferD, GBufferE (static shadowing), the GIWorks normal (FP16),
   with emissive into SceneColor (FloatRGBA). Reversed infinite depth, near plane 1.
2. Scene depth resolved to a texture.
3. The sun: per cascade a depth pass and a projection into the light attenuation
   buffer (stored as the square root; cleared to white, unshadowed). Cascade splits
   follow `ComputeAccumulatedScale` (0x8aba90) and `GetShadowSplitBounds` (0x8bf510);
   the whole-scene shadow constructor (0xff5730) snaps the cascade centre to four
   texels; the depth bias (0x10157a0) is CSMDepthBias (20) / depth range × world size
   of a texel × the light's ShadowBias. The shadow map is r.Shadow.MaxResolution
   texels square, 9000 in the demo's device profile.
4. `TDeferredLightPS` adds the sun into SceneColor, with NVIDIA's lunar BRDF changes
   (the polarizing filter weight and an opposition surge term).
5. Post processing: the LUT blender renders the 16³ colour-grading volume from the
   blended post-process volumes (the always-on ALLMODES volume brings the lunar LUT,
   film curve, vignette and grain); Matinee fades enter as its overlay colour; the
   tonemapper (permutation 0x6fe of the table at 0x16ac710) applies the film curve
   (`FilmPostSetConstants`, 0x1056b50), grain and vignette and writes gamma-encoded
   colour.

## Post processing before the tonemapper

AddPostProcessingPasses (0x103cee0) with this content's settings:

1. Temporal AA (0x1038aa0, pass 0x105f250): FPostProcessTonemapVS with
   FPostProcessTemporalAAPS10. Two jitter positions, (-0.5, 0) and (0, +0.5) pixels
   (r.TemporalAASamples 2), added to the projection. Filter weights for the 3x3
   neighbourhood are exp(-2.29 |d|^2) around the half jitter, normalized, plus
   low-pass weights at a quarter of the distance. CameraMotion holds the coefficients
   of the camera velocity (from the current and previous view-projection) the shader
   evaluates per pixel from its depth. History resets on camera cuts.
2. Motion blur (enabled by 0x1025ff0: MotionBlurAmount 0.5, MotionBlurMax 5,
   r.MotionBlurQuality 4, no camera cut). The velocity target is cleared and nothing
   draws into it, so the setup pass (0x105e190) flags every half-resolution texel for
   camera motion; its second target is the half colour with linear depth in w.
   QuarterResVelocity (downsample quality 0), a Gaussian soft edge of
   r.MotionBlurSoftEdgeSize 1, FPostProcessMotionBlurPS4 (parameters 0x1079500:
   PrevViewProjMatrix = translation by the view origin's change times last frame's
   jittered view-rotation-projection; MotionBlurParameters = (s/m, -s/m h/w, 2m,
   -2m w/h), s = 0.5 x MotionBlurTimeScale x amount, m = max / 100;
   MotionBlurTimeScale = 1 / (30 max(dt, 1/120))), then the recombine at full size.
   The PS skips texels moving under about two pixels.
3. SceneColorHalfRes: downsample (quality 1).
4. Eye adaptation: FPostProcessHistogramCS (32x32 texels per group, a 64-bin log2
   histogram per group, from HistogramLogMin/Max), the reduce pass (second row carries
   last frame's exposure), FPostProcessEyeAdaptationPS into a 1x1 target, adapting at
   AutoExposureSpeedUp/Down between the brightness limits; the level overrides none
   but AutoExposureBias.
5. Bloom (0x1036a30): BloomSetup (threshold on exposure-scaled luminance), four
   further half downsamples, then five separable Gaussian stages (Bloom5Size on the
   smallest to Bloom1Size on the setup output), each adding the previous, tints scaled
   by 1/5. The radius is axis size x BloomSize x 0.02 texels, at most 32 bilinear
   samples; past r.FastBlurThreshold (7) the horizontal pass runs at half width.
   Lens flares follow on the bloom.

Screen-space AO runs before lighting (0x101caa0: r.AmbientOcclusionLevels 3, r.HBAOEnable
0) and feeds BasePassAO (AmbientOcclusionStaticFraction 1), the ambient cubemap and
the light propagation volume. This level's volume sets no ambient cubemap and an LPV
intensity of 0, and the base pass writes no light, so the AO has nothing to darken
until the VXGI pass is ported.

## Tessellation

Materials with displacement are cooked with tessellated shaders only (the plain
vertex shader type exists, but writes hull-shader control points). FLocalVertexFactory
draws them as 12-control-point patches through the mesh's PN-AEN adjacency index
buffer; the hull shader has a control-point phase (three output control points with
dominant-edge and dominant-vertex data) and fork phases for the tri-domain factors,
`fractional_odd` partitioning, `triangle_cw` output, maximum factor 64. The domain
shader displaces along the normal by the material's displacement texture. Shadow
depths use the TShadowDepthVS/HS/DS counterparts.

The port runs those stages without a tessellation stage (`src/render/tess.rs`): the
vertex and hull shaders as compute, D3D11's tessellator as a compute shader, the
domain shader as the vertex shader of an indexed indirect draw. A frame tessellates
about 50,000 patches into four million triangles, and three things keep that from
being done more than once:

- A pass's patches, of all its draws, go through the tessellator together: one
  dispatch counts every patch's points and indices, one invocation gives each draw
  its place in the buffers, one dispatch writes them. A dispatch per draw took as
  long as its longest patch, some 370 times a frame.
- The cascades of the sun's shadow run the same shadow depth vertex and hull
  shaders on the same patches. A cascade's matrix reaches only the domain shader
  (the port checks that no loose constant of the pass is read by the other two), so
  the second cascade draws what the first one recorded.
- The shadow depth hull shader computes the same factors as the base pass's (the
  material's patch constant function, from world positions and the view), so the
  shadow pass runs its own vertex and hull shaders, for its domain shader, and
  draws the points and indices the base pass made. `cargo run --release --example
  bench` compares the factors of the two, bit for bit, for every patch both drew:
  none differed at seven points of the sequence.

The projection of a cascade reads the shadow depth buffer itself, as D3D binds one
(point samplers and gathers only), where the port first copied each 9000² map to a
colour texture.

`APOLLO_PROFILE=each` with the benchmark prints when each pass of a frame began and
ended on the GPU, `APOLLO_TESS_SPLIT=1` with it the tessellation stages apart, and
`APOLLO_NO_TESS_SHARE` and `APOLLO_NO_TESS_REUSE` switch the second and third of the
above off. On an M3 Pro at 1280×720 a frame at 40 s went from 48 ms to 26 ms, of
which 9 ms is recording, and the browser from 34 to 60 frames a second.

## Sequence

`MatineeActor_1` plays on level load: 52 seconds, a director track cutting between
seven camera groups, move tracks (position and Euler roll, pitch, yaw) with curve
tangents set like `FInterpCurve::AutoSetTangents`, and a fade track. The cameras are
CameraActors with the class defaults: 90° horizontal field of view, aspect ratio
constrained to 16:9.

# Design Garage engine notes

Addresses refer to DesignGarage.exe (image base 0x400000), scenixrt8.dll (0x10000000) and
scenix8.dll (0x10000000) of Design Garage 1.2.

## Content

- `DesignGarageInstaller.1.2.msi` holds DesignGarage.exe, the Qt, SceniX 8 and OptiX DLLs,
  `Default.sf` and `Scene 1–9.sf` with thumbnails, and `res/models/{vehicles,environments}`.
  Each folder there has a `.sbf` model, an `.xml` list entry and `.mf` styles.
- `.xml`: `<model name filename thumbnail>` with `<style name filename>` entries.
- `.mf` (styles) and `.sf` (scenes) are TinyXML. They contain `<RTFx name override>` material
  entries and their parameters, plus `<element name="modelfile|environment|vehicle">`. Scenes
  also have an `RTFxSceneAttribute` block (sun, sky coefficients, exposure, bloom, vignetting,
  gamma, camera lens) and four `<camera>` presets. `$models$` means `res/models`.

## SBF (SceniX binary) — SBFLoader::load 0x461ea0

- The header is `#SBF` with version bytes 1.0.0/8. The u32 at 0x22 is the offset key and the
  byte at 0x26 is the data key. The scene offset is at 0x2c.
- Every offset is stored XOR the key. Strings and bulk arrays (vertex attributes, pixels) are
  XOR the data byte (0x43eb20). Index arrays and RTFx parameter values are stored plain.
- An object header is 0x20 bytes: +4 code, +0x14 name, +0x18 annotation, +0x1c hints.
  The shipped files use 0x402 Group, 0x405 Transform (trafo_t at +0x48), 0x401 GeoNode
  (`{StateSet, count, drawables}`), 0x302 Triangles (+0x20 VertexAttributeSet, +0x28 indices),
  0x301 VertexAttributeSet (16 slots `{size, type, count, offset}` at +0x28; 0 position,
  2 normal, 8/9 texcoord0/1, 14 tangent), StateSet→StateVariant→StatePass, 0x60e RTFx (20-byte
  parameters `{name, -, -, count, type, size, value}`, where texture parameters put a 0x605
  TextureAttributeItem offset in `size`) and 0x611 RTFxProgram (PTX lump).
- Pixel formats (scenix8 `numberOfComponents` 0x100b2460): 1 RGB, 2 RGBA, 3 BGR, 4 BGRA,
  5 luminance, 6 luminance alpha; 8-bit.

## Materials — 0x42add0 / 0x42a9b0 / 0x424870

The RTFx annotation `override NAME` selects `rtd_NAME_ptx.rtfx`; otherwise `default` selects
`rtd_uber`. Swapping programs keeps the parameters that both programs share, gives new ones the
PTX initializer values, and always keeps texture parameters. Styles set the override before the
swap, so SBF values such as `componentState` and `diffuseTexCoordID` survive the change to
`phong`.

## Renderer — scenixrt8

- RTTraverser defaults (0x100328c0): epsilon factor 16, depths 3/3/4. DesignGarage sets
  maxReflectionDepth and maxRefractionDepth to 5 every frame (0x41bd60).
- `sceneEpsilon` = factor × FLT_EPSILON × the scene bounding sphere radius (0x10025ea0).
- `intersect.cu` (scenixrt8 PTX 12): the edge-cross formulation reported as faceNormal
  (unnormalised). Attributes are `a2·γ + (a0·α + a1·β)`.
- Entry points 0 `montecarlo_ray_generation` and 1 `whitted_ray_generation`; 2 and 3 are the
  `time_view` variants. Miss: 0 `montecarlo_miss` (sky with overcast), 2 `whitted_miss`.
  Ray types: 0 radiance, 1 shadow, 2 Whitted.

## Frame — RTRenderAreaGLHDR 0x426750

1. The OptiX launch writes the deposit buffer.
2. `sampleDeposition.cg` keeps a running average in ping-pong RGBA32F targets
   (iterationIndex).
3. `fragmentBloomX` runs into a blur target.
4. `tonemap.cg fragment` does the vertical bloom, the Yxy tone curve Y/(Y+1), vignetting and
   1/gamma.
5. After a Whitted launch, the tone mapping goes to an RGBA8 texture and `fxaa.cg` (FXAA 3.11
   extreme) draws to the screen (0x424f30/0x4254d0).

Render targets clamp to the edge; the final passes sample them with GL_LINEAR.
`fExposureLevel` = 10^(exposure − 2.2) (0x424c50). Defaults: bloom 0.07, vignetting 0.3,
gamma 2.2 (0x425610).

## Sky — class Sky

- Coefficients c0–c4 and the zenith Yxy (×1000 for Y) divided by the sun-direction divisor
  (0x4333a0) become `inv_divisor_Yxy`.
- The sun colour (0x4339c0) comes from a 38-wavelength solar spectrum, attenuated by Rayleigh,
  aerosol (turbidity), ozone and water vapour terms (0x433120, tables at 0x471038). It is
  integrated against the CIE table at 0x470dd0, scaled by 683, converted XYZ→sRGB and
  divided by 1000.
- The unrolled loop pairs X with the next wavelength's samples. The port keeps that quirk.
- Checked against Default.sf: c0–c4 and inv_divisor match exactly; the sun colour agrees to
  2×10⁻⁵.
- `sunDirection` = (sin θ sin φ, cos θ, sin θ cos φ) (0x419590). SunWidget.qml maps the
  widget: radius → θ (linear to π/2), atan2(x, y) → φ.

## Camera — DOFCamera

- The sensor is 3.5 units wide.
- sensorDistance = 1/(1/f − 1/max(2f, focus)) (0x407fc0).
- lensRadius = f / (2·(((N−0.95)/64.05)²·64.05 + 0.95)), or 0 above N = 64 (0x407d70).
- The ray generation inverts the image through the lens, so U = right and V = up.
- UI ranges come from the QML: DOF (f-number) 0.95–65 with stepsPower 3.5, FOV (focal length)
  1.4–30 with stepsPower 4, bloom 0–0.2, vignetting 0–1, gamma 1.2–5.2, exposure 0–6,
  turbidity 2–16, overcast 0–1. The slider maps t to min + (max − min)·t^stepsPower.

## Navigation — CustomCameraManipulator (0x405400–0x407c20), nvui::CameraManipulator

- Speed 0.001 and speed factor 2 (scenix8 0x10229400).
- Wheel dolly: speed × (4 with Shift, 0.25 with Ctrl) × target distance × ticks. Focus becomes
  max(2f, focus − Δ) (0x405800).
- Orbit: ±90° per half window about world Y, then about camera X (0x4061f0).
- Pan: rotation by the normalised delta (0x405da0).
- Roll: the change of the pointer's angle about the centre (0x405fa0).
- Set pivot ray-casts and points the camera at the hit (0x406460).

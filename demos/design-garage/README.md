# Design Garage

A Rust and WebGPU port of NVIDIA's Design Garage (2010, GeForce GTX 480): an OptiX ray tracer
for configuring cars. You pick a car, its paint style and an environment, move the sun, and
change the lens and post processing. While the camera moves, the demo ray traces the scene
recursively with sun light only. When the camera rests and HQ is on, it path traces the view
and refines it with every pass.

**Play:** https://design-garage-port.pages.dev (needs WebGPU)

## How it works

- **Shading is the original code.** `src/ptx.rs` translates the six OptiX programs compiled
  into DesignGarage.exe (`:/programs/rtd_*_ptx.rtfx`: ray generation and miss, uber, phong,
  metal, glass, car paint) from PTX 1.4 into WGSL, one instruction at a time. OptiX variables
  map to the hit record, the payload, the context block and the material block. `_rt_trace`
  calls the traversal for its ray type, and `_rt_ignore_intersection` and `_rt_terminate_ray`
  return any-hit status codes. WGSL has no recursion, so each Whitted closest-hit program runs
  as a coroutine. It suspends at each `rtTrace`, saving only the registers that liveness
  analysis finds live, and a frame stack drives the recursion.
- **SceniX/OptiX infrastructure is reimplemented to match.** The `.sbf` reader is in
  `src/sbf.rs`. The triangle intersection repeats the operation order of scenixrt8's
  `intersect.cu` PTX. Attributes are interpolated the same way. The traversal is a BVH
  (`src/bvh.rs`).
- **The CPU side is decompiled.** This covers the Preetham sky and the spectral sun colour
  (Sky, 0x4333a0/0x4339c0; it reproduces the values stored in the scene files), the thin-lens
  camera (DOFCamera, 0x407fc0/0x407d70) and the RTFx material override rules
  (0x42add0/0x42a9b0). It also covers frame scheduling (0x41bd60: the Whitted entry point
  while you navigate or with HQ off, path tracing otherwise, both depths 5) and the
  navigation (CustomCameraManipulator).
- **Post processing is ported from the Cg resources:** running-average deposition, bloom,
  Yxy tone mapping with exposure 10^(e−2.2), vignetting and gamma, and FXAA 3.11 after
  Whitted frames.

Details and addresses: [docs/ENGINE.md](docs/ENGINE.md).

## Controls

The web page has the original's ribbon (Scene, Vehicle, Environment, Camera, Lighting,
Customize), toolbar (Load, Save, Cameras, Save Image, Get Material, Set Focus, Set Pivot, HQ)
and status bar. The keys and mouse actions are the original's:

| Input | Action |
| --- | --- |
| Left drag / Ctrl+left / middle (or Shift+left) / Ctrl+middle | Orbit / pan / truck / roll |
| Wheel (Shift fast, Ctrl slow), W / S | Dolly, double / halve the speed |
| Right click, Ctrl+right, Alt+right | Set pivot, set focus, get material |
| 1–4 (Ctrl stores) | Camera presets |
| A, F, Space, F1, F2, F3, Esc | Zoom all, full screen, rendering on/off, help, camera cycle, statistics, hide the interface |

The native build (`scripts/dev.sh run`) uses the same keys. It also has shortcuts in place of
the ribbon: H (HQ), PageUp/PageDown (scenes), V (vehicles), E (environments) and T (styles).

## Build and run

The original files are not in this repository. Install Design Garage 1.2
(`DesignGarageInstaller.1.2.msi`) or extract it with `msiexec /a` under Wine, then link the
`NVIDIA Corporation/Design Garage` folder as `data/`.

```sh
scripts/dev.sh run                          # native window (Default.sf)
scripts/dev.sh shot 'Scene 9' out.png       # headless 256-pass path traced frame
scripts/dev.sh web && scripts/dev.sh serve  # browser build at http://localhost:8642
scripts/deploy-cloudflare.sh                # Pages project design-garage-port, with the content
scripts/dev.sh check                        # fmt-free checks and tests (WGSL validated by naga)
```

`scripts/content.sh` bakes the content for the web build. It writes the scene, style and list
files with the RTFx programs into `base.pack`, and one model per `.sbf` with its BVH. It adds
the thumbnails and the interface images from the exe's Qt resources. The output is
xz-compressed and split under the 25 MiB Pages limit into `dist/local/` (git-ignored, 364 MB).

## Accuracy and known differences

- Checked against the original's saved scene thumbnails (`Scene N.png`) only, which match
  closely. The original needs CUDA/OptiX on a GTX 400-class GPU and does not run under Wine
  on a Mac, so there are no captured reference frames.
- GPU `sin`, `cos`, `exp2`, `log2`, `rsqrt` and division stand in for the PTX `.approx`
  instructions. Small numeric differences follow from that.
- `sceneEpsilon` uses the half diagonal of the scene's bounding box in place of the SceniX
  bounding sphere.
- Navigation: orbit, pan, roll and wheel dolly follow the decompiled manipulator. Truck moves
  the camera in the view plane at the pivot distance; the original scales by a pick depth.
  Zoom All fits the bounding sphere to the field of view.
- Not ported: the debug "time view" entry points (P, which needs a GPU clock), stereo, Load
  DAE (Collada import), and the screen-shot-to-wallpaper debug button. The native build has
  no ribbon.

# Engine and comparison

Endless City assembles towers, floating machinery, and neighborhoods by evaluating productions from the shipped L-system. Text NMA supplies the rules, meshes referenced by each shape, and attachment points. The binary NMB streams include 107 part vertex sets and six background sets. Their filenames end in `.gz`, but the extracted payloads start with an NVScene header. The content preparation script extracts selected NPK members, resolves their original archive compression, and prepares GPU textures. The normal and vector-displacement sets have 92 layers each.

`city.rs` implements the grammar’s transform and material stack, branching, random choices, box and rotation placement, and shape attachments. It seeds each streamed district by coordinate so that revisiting a district regenerates the same city. The renderer keeps a five-by-five district window and chooses a subdivision density based on the projected size of each part. The vertex shader applies the original object-space displacement vector and the floater motion. The forward material pass uses the original atlas, material sliders and day and dusk sky maps. A depth-based light pass, animated smoke, sun shadows, ground fog, and screen-space occlusion complete the scene.

Both players use the original soundtrack and proximity-weighted car and building ambience. They share the navigation and render controls. The browser host provides its own controls and audio activation.

## REA evidence

Analysis used REA 6.10.1 with Ghidra 12.2. The official package exposes the `rea` executable through `npx -y rea-agents@6.10.1`. Use the extracted 32-bit player for the addresses below.

```sh
npx -y rea-agents@6.10.1 analyze /path/to/bin/EndlessCity.exe --provider ghidra
npx -y rea-agents@6.10.1 decompile-all /path/to/bin/EndlessCity.exe --provider ghidra --output /path/to/analysis
```

| Address | Recovered behavior |
| --- | --- |
| `0x63f68a`, `0x63bab0`, `0x682980` | NPK member decoding before zlib inflation |
| `0x6397c0`, `0x6397f0`, `0x6de930` | Random state, bounded selection, and branch seed mixing |
| `0x6e5360`, `0x6de890`, `0x6e5f10` | Production depth, local evaluation limits, and level-aware rules |
| `0x6e6460`, `0x6e9700`, `0x6df720` | Box and rotation placement, and attachment transforms |
| `0x703b10` | Music and traffic sound loading |
| `0x70a040`, `0x707e10`, `0x6f0900` | Startup scripts, navigators, and the original default camera pose |

## Parity status

The original ran under CrossOver after a local compatibility adjustment to its adapter check and a CUDA import shim. Its live frame and the supplied HLSL and slider files were used to compare architecture, materials, fog, lighting and navigation. The port remains short of frame-for-frame parity. It uses discrete portable mesh subdivisions where Direct3D used per-edge hardware tessellation, and the original district seed mapping, collision-aware flight paths, traffic flocking, depth-of-field and motion blur, and stereo output remain incomplete.

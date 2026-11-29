# G-SYNC Pendulum engine notes

Version 1.13 of the [NVIDIA installer](https://us.download.nvidia.com/downloads/cool_stuff/demos/Setup_G-SYNC_1.13.exe) contains the 32-bit and 64-bit players, `demo.npk`, and a readme. These notes use the 64-bit player.

## Evidence

Use REA 6.10.1 with Ghidra 12.2. The npm distribution that provides `rea` is `rea-agents`.

```sh
npx -y rea-agents@6.10.1 analyze /path/to/VRR64.exe --provider ghidra
npx -y rea-agents@6.10.1 decompile-all /path/to/VRR64.exe --provider ghidra --output /path/to/analysis
```

| Evidence | Behavior |
| --- | --- |
| `0x140232af0` | Advances the pendulum’s phase with elapsed animation time and applies a cosine swing to its X/Y coordinates. The scene sets 0.9 rad/s and a 0.5 rad amplitude. |
| `0x14022f3f0` and `0x140230330` | Reset zeroes the swing phase and the test bar’s phase. The bar travels from left to right once per half-period. |
| `0x140230960` and `0x140230520` | A sine interpolates frame **period** between the reciprocal FPS bounds. The original can spend the remaining time sleeping or adapt a workload to reach that period. |
| `0x14022f280` | Routes the three presentation modes to swap-chain VSync and a separate driver path. |
| `0x140231f80` and `0x1402312d0` | Locate the orthographic shadow camera and derive its position and lighting direction from the authored sun sliders. |

## Scene and content

The NPK directory gives the packed and unpacked lengths for each member. The converter applies the eight-byte `bogomojo` mask XORed with the byte index modulo 256. Unequal lengths mark zlib-compressed members. The v9 `.dmesh` draw records identify the index stream and range for each material. The converter retains the authored positions, normals, UVs, and indices, dropping tangent streams unused by this effect. It also retains the 16-bit float cube faces in storage order with their original mips. The two DXT1 textures decode from their authored mip levels. The TGA images follow the original loader’s bottom-up upload convention.

`simplescene.nmb.gz` puts the real gazebo and pendulum before the mirrored geometry. The marble patio blends over that reflection, then the terrain draws against the accumulated depth. Lighting uses the original spotlight, filtered depth shadow, marble and baked ambient occlusion, brass environment reflections, ground maps, and fog. The final shader combines two widths of bloom, applies the original vignette, and substitutes the moving bar in pattern mode.

## Parity

CrossOver ran the original D3D demo on macOS. The reference capture was used to check the default camera, silhouettes, lighting orientation, and mirrored patio. The Rust scene still differs around some shadow edges and in the strength and spread of highlights. The WebGPU and native Metal backends use a four-sample render target with an optional double-resolution pass. The original uses an eight-sample target when supersampling, plus its own bloom target sizing and startup fades.

The port models an unsynchronized refresh by stitching two consecutive scene frames at a simulated scanline. Fixed refresh uses a double-buffered vblank model. Variable refresh displays whole frames at the source cadence, bounded by the host redraw cadence. Playback on a physical NVIDIA G-SYNC display and the original Windows driver integration remain outside the verified parity. The web controls use a gallery interface and the native player uses keyboard shortcuts.

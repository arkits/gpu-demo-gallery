# Port review · December 2, 2026

The production smoke check opened all 72 gallery routes in desktop Chrome on macOS. Each returned HTTP 200. The table records the browser signal observed for each entry. A still marker is set by the player after rendering. GPU submissions show execution and can include shader warm-up. Neither check measures fidelity to the original executable.

The final column records selected differences from the port’s engine notes and player source. Original-hardware captures, mobile browsers and sustained frame-time profiles remain outside this check.

| Port | Browser evidence | Parity and open work |
|---|---|---|
| [Demoroom](../demos/demoroom/docs/ENGINE.md) | Still rendered | Projector geometry behind its projection plane is unlit. Timing assumes 60 Hz. |
| [ATB-TV](../demos/atb-tv/docs/ENGINE.md) | Still rendered | Specular exponent is inferred. Timing assumes 60 Hz. |
| [Flip](../demos/flip/docs/ENGINE.md) | Still rendered | Joystick fly mode and status text are absent. |
| [Grand Bleu](../demos/grand-bleu/docs/ENGINE.md) | Still rendered | Animal paths, schools, automatic cameras and gravity remain incomplete. |
| [Racing](../demos/racing/docs/ENGINE.md) | Still rendered | Missing paired half-screen views, engine audio, speedometer and free camera. |
| [Valley of Ra](../demos/valley-of-ra/docs/ENGINE.md) | Still rendered | Recording, playback, help, free camera and several rendering switches are absent. |
| [Wizards Tower](../demos/wizards-tower/docs/ENGINE.md) | Still rendered | Bats and warriors (B, M or `-monster`), sound (`-sound`) and networked play are absent; the original starts without them too. The white rim in room 2 follows the file but is unconfirmed. |
| [S3D Victory](../demos/s3d-victory/docs/ENGINE.md) | Still rendered | Output uses full colour precision. The original used 16-bit colour and had a frame-rate display. |
| [Borg](../demos/borg/docs/ENGINE.md) | Still rendered | Restored the bare cube at startup. Original help text and single-texture fallback remain absent. |
| [Donut](../demos/donut/docs/ENGINE.md) | Still rendered | The opening, help and information text are in but unconfirmed against the original; the one-texture-unit fallback is absent. |
| [Surf](../demos/surf/docs/ENGINE.md) | Still rendered | Patch subdivision uses one level across the surface. Lighting and UV generation remain approximate. |
| [60Hz / 30Hz / 15Hz](../demos/sixty-hertz/docs/ENGINE.md) | Still rendered | Chrome ball shading is approximate. Original preset saving needs verification. |
| [MGA-G200 Tech Demo](../demos/mga-g200/docs/ENGINE.md) | Still rendered | Launcher and in-demo resolution, filtering and buffering overlay are absent. |
| [Rage Dawning](../demos/dawning/docs/ENGINE.md) | Still rendered | Particle systems and their emitter lights are in but unconfirmed against the original; educational mode and music fades are absent. |
| [Bubble](../demos/bubble/docs/ENGINE.md) | Still rendered | Help box is absent. Environment depth handling differs. |
| [G400 Tech Demo](../demos/matrox-g400/docs/ENGINE.md) | Still rendered | Missing developer camera, bookmarks, statistics, filtering and bump switches. |
| [Lightning](../demos/lightning/docs/ENGINE.md) | Still rendered | Lighting is evaluated per pixel. The original interpolates vertex lighting across grids. |
| [Grove](../demos/grove/docs/ENGINE.md) | Still rendered | Panel position differs on wide screens. Panel layout and timing are inferred. |
| [Principles of Shading](../demos/principles-of-shading/docs/ENGINE.md) | GPU submissions | Mip selection, antialiasing and point sizing differ. |
| [Creature](../demos/creature/docs/ENGINE.md) | Still rendered | Caustic mipmaps and antialiasing differ. Menu and help screen are absent. |
| [Grass](../demos/grass/docs/ENGINE.md) | Still rendered | Sun visibility uses terrain occlusion instead of a depth-buffer read. |
| [Small Pond](../demos/pond/docs/ENGINE.md) | Still rendered | Fading photographs are composited differently. Field of view is inferred. |
| [Toy Soldier](../demos/toy-soldier/docs/ENGINE.md) | Still rendered | Automatic shots, menu and drawing modes are absent. Panic trajectories are approximate. |
| [Crystal Ball](../demos/crystal-ball/docs/ENGINE.md) | Still rendered | Wallpaper transitions, menu sprites and alternate rendering modes are absent. Lightning turns the port's inferred light. |
| [Radeon's Ark](../demos/radeons-ark/docs/ENGINE.md) | Still rendered | Effect-sample menu and feature switches are absent. |
| [ATI Dolphin](../demos/radeon-8500/ENGINE.md) | GPU submissions | Material lighting is estimated. Shadow passes and original menus remain incomplete. |
| [ATI Nature](../demos/radeon-8500/ENGINE.md) | GPU submissions | Reflection and refraction passes draw the visible scene without the original visibility lists. |
| [ATI Rachel](../demos/radeon-8500/ENGINE.md) | GPU submissions | Face-position scale and bias and material lighting are estimated. |
| [ATI Island 1](../demos/radeon-8500/ENGINE.md) | GPU submissions | Teleport sequence, shadows and particle systems remain incomplete. |
| [ATI Island 2](../demos/radeon-8500/ENGINE.md) | GPU submissions | Water visibility lists, teleport sequence and shadows remain incomplete. |
| [ATI Island 3](../demos/radeon-8500/ENGINE.md) | GPU submissions | Teleport sequence and original camera entrance remain incomplete. |
| [ATI Treasure Chest](../demos/radeon-8500/ENGINE.md) | GPU submissions | Showpiece placement and lighting are estimated. Shader Model comparison modes are incomplete. |
| [Chameleon](../demos/chameleon/docs/ENGINE.md) | Still rendered | Draw and camera menus and their sprites are absent. |
| [Zoltar](../demos/zoltar/docs/ENGINE.md) | Still rendered | Draw styles, camera modes and panning are absent. Far plane and register precision differ. |
| [KyroToon](../demos/kyro-toon/docs/ENGINE.md) | Still rendered | Missing frustum culling, loading image, benchmark and menus. |
| [Still Life](../demos/still-life/docs/ENGINE.md) | Still rendered | D3DShell menus, text windows and free camera are absent. |
| [Bugs](../demos/bugs/docs/ENGINE.md) | Still rendered | Flock trajectories, foot arcs and sound attenuation are approximate. |
| [Wolfman](../demos/wolfman/docs/ENGINE.md) | Still rendered | Fur fins, original camera modes, menu artwork and light controls are absent. |
| [Squid](../demos/squid/docs/ENGINE.md) | Still rendered | Fluid grid and draw and navigation menus are absent. Tentacle motion is approximate. |
| [Tidepool](../demos/tidepool/docs/ENGINE.md) | Still rendered | Water uses one simulation grid. Steam, lens flare and the alternative pool are absent. |
| [Car Paint](../demos/car-paint/docs/ENGINE.md) | GPU submissions | Mirror near-plane clipping and reflection multisampling differ. |
| [NPR Hatching](../demos/npr-hatching/docs/ENGINE.md) | GPU submissions | Original menus, stereo and benchmark modes are incomplete. |
| [Natural Light](../demos/natural-light/docs/ENGINE.md) | GPU submissions | Original menus, stereo and benchmark modes are incomplete. |
| [Bear](../demos/bear/docs/ENGINE.md) | GPU submissions | Free-camera range is limited by the flat forest backdrop. Clip planes and camera interpolation differ. |
| [Dawn](../demos/dawn/docs/ENGINE.md) | Still rendered | Shader registers are clamped without 12-bit rounding. Sunning does not inherit every dance joint. |
| [Kyro Energy](../demos/kyro-energy/docs/ENGINE.md) | Still rendered | Second procedural set, toon and wireframe styles and menus are absent. |
| [Light Scattering](../demos/light-scattering/docs/ENGINE.md) | Still rendered | Separate angular and step-size sliders are absent. |
| [Parhelia Reef](../demos/parhelia-reef/docs/ENGINE.md) | Still rendered | Transparent fish, jellyfish, coral and glare lack requested depth sorting. |
| [Timbury](../demos/timbury/docs/ENGINE.md) | Still rendered | Light-angle target and softening-radius slider behaviour remain unresolved. |
| [Ogre](../demos/ogre/docs/ENGINE.md) | Still rendered | Single-animation digit shortcuts are absent. Body subdivision is uniform. |
| [Pipe Dream](../demos/pipedream/docs/ENGINE.md) | GPU submissions | Camera spline and motion blur differ. Portal culling, benchmark and stereo are absent. |
| [Chimp](../demos/chimp/docs/ENGINE.md) | GPU submissions | Camera splines and clipping differ. Original menus, stereo and benchmark are absent. |
| [Blobby Dancer](../demos/blobby-dancer/docs/ENGINE.md) | Still rendered | Spring integration, movement paths, weights and the reflection mask differ. |
| [Last Chance Gas](../demos/gas-station/docs/ENGINE.md) | Still rendered | Menu edges lack the original multisampling. The G screenshot control is absent. |
| [Clear Sailing](../demos/clear-sailing/docs/ENGINE.md) | Still rendered | Developer slider panel is absent. Mouse rates are inferred. |
| [Double Cross v1.4](../demos/double-cross/docs/ENGINE.md) | GPU submissions | Legacy wireframe variants and original menus remain outside the playback path. |
| [Crowd](../demos/crowd/docs/ENGINE.md) | GPU submissions | Chapter shader warm-up trades startup time for smooth camera cuts. Original menus are absent. |
| [Subsurface Scattering](../demos/subsurface-scattering/docs/ENGINE.md) | GPU submissions | Original menus and legacy wireframe variants remain outside the playback path. |
| [Dangerous Curves v1.3](../demos/dangerous-curves/docs/ENGINE.md) | GPU submissions | Original menus and legacy wireframe variants remain outside the playback path. |
| [The Assassin v1.0](../demos/the-assassin/docs/ENGINE.md) | GPU submissions | Original menus and legacy wireframe variants remain outside the playback path. |
| [Mad Mod Mike](../demos/mad-mod-mike/docs/ENGINE.md) | Still rendered | Adaptive subdivision, cloth physics and eye tracking are absent. Shadow and highlight passes differ. |
| [Toy Shop](../demos/toy-shop/docs/ENGINE.md) | GPU submissions | Original menus and legacy wireframe variants remain outside the playback path. |
| [GeoForms](../demos/radeon-8500/ENGINE.md) | GPU submissions | Isosurface and scattering are approximated. Depth peeling, HDR motion blur and system audio capture differ. |
| [Box of Smoke](../demos/box-of-smoke/docs/ENGINE.md) | GPU submissions | Volume-edge sampling, water-hit precision and box-thickness computation differ. |
| [Human Head](../demos/human-head/docs/ENGINE.md) | Still rendered | Developer slider panel, recording and playback controls remain incomplete. |
| [Cascades](../demos/cascades/docs/ENGINE.md) | GPU submissions | Preset saving and developer file controls are absent. Volume slices incur an extra GPU copy. |
| [Supersonic Sled](../demos/supersonic-sled/docs/ENGINE.md) | GPU submissions | Skid and debris physics still differ after an explosion. |
| [Stone Giant](../demos/stone-giant/docs/ENGINE.md) | GPU submissions | Restored benchmark debug pause. Alternative diffusion depth of field and the I3DL2 reverb submix remain absent. |
| [Design Garage](../demos/design-garage/docs/ENGINE.md) | GPU submissions | GPU time-view instrumentation and stereo remain absent. |
| [Endless City](../demos/endless-city/docs/ENGINE.md) | GPU submissions | NVIDIA 3D Vision output is absent. Original-to-port instance comparison found duplicate placements. |
| [G-SYNC Pendulum](../demos/gsync-pendulum/docs/ENGINE.md) | GPU submissions | Display timing is simulated. Physical scanout follows the browser and monitor. |
| [Apollo 11](../demos/apollo-11/docs/ENGINE.md) | GPU submissions | Missing VXGI bounce lighting, screen-space ambient occlusion and Blueprint execution. |

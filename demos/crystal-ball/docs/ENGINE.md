# Crystal Ball engine notes

Source evidence is the extracted demo data and static decompilation of the viewer using
`npx -y rea-agents@6.10.1 decompile-all` with Ghidra. Addresses refer to that viewer.
The binary reader consumes each model in full and validates resolved resources and vertex indices.

`castles_setup.txt` names the light castle, dark castle and outside ball models. The DX7 viewer traverses these at `0x401500`, with branches named `LIGHT_INSIDE_BALL`, `DARK_INSIDE_BALL` and `OUTSIDE_BALL`. The files use a group and transform hierarchy, inline render passes, and an environment node at kind `0x100000b1`. Texture paths include their directories, which matters for the repeated brass and window filenames.

The ball is drawn as the original's passes have it: its far wall shows the castle's environment map by the wall's normal, the castle stands inside it, and the glass goes over everything. The glass shows the desert around the ball mirrored, and is more see-through where one looks straight at it; how much comes from the alpha of the environment map in the camera's axes. The dark castle uses object-space normal maps. The original six face lists make the cube maps. The castle change follows the two one-second phases at `0x4048d0`: the glass clouds, the castle and its music change, then the glass clears. The snow uses 2,000 flakes moving on spheres as seen at `0x402350` and `0x404040`, drawn as small quads facing the camera; those that have come down are not drawn.

Lightning (`0x4031b0`, `0x403640`, `0x404770`): while the dark castle is shown and no strike is under way, one begins when its time has come, first five seconds after the castles changed (`0x403870`), then 3 to 10 seconds after the last one began. `thunder.wav` plays, and for 1 to 3 seconds the viewer's main light (`VWR_MAIN_LIGHT`) is turned by a yaw and a pitch (`0x42f830`, as D3DX makes a rotation of them): each a part of a random angle within 1.5 radians either way, plus up to half a radian either way anew every frame. The part falls from all of it to none by the middle of the strike, then is all again and rises to twice. Afterwards the light has its own turn back (`0x40dc60`). The L key (`0x404e6b`) strikes at once in either castle, or makes a strike under way end a second later. The random numbers are the C runtime's `rand`.

After 30 seconds without input (`0x4ce2e0`) the viewer changes castles by itself, and does more that was not read; the port does not.

Approximate or inferred: the old combiners, the optical coefficients, the flight into and out of the ball (1.6 s) and the size of the flakes; the port's light directions, which lightning turns in place of the original's main light. Left out: the wallpaper replacement during camera motion, the UI sprites and the alternate render modes. The NVIDIA logo's key is N here (the port's own switch).

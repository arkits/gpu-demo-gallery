# How Donut draws

Addresses are in `donut.exe`, decompiled with REA and Ghidra and never run. [I] marks
inferences.

- `.dat` files are TGA pictures, 256 by 256. Their first row, the bottom one, is t = 0.
- The torus has 50 by 50 quads, an outer radius of 1 and an inner one of 0.25 (0x408ab0),
  with a normal, a tangent and their product at each corner. Pictures repeat four times each
  way. 0.8 of the half width for each unit, from 2 away (0x4070f0).
- Light (0x403c90), in the torus' own space (0x403d70): 32 + 192 N·L of 255, and for the plain
  mode a highlight of 128 (R·E N·L)^8, from direction (1, 1, 2).
- Modes (0x4048b0, for two texture units):
  - Plain: picture × light + highlight.
  - Bumps: heights less the same heights moved toward the light, plus 0x7f, all clamped. By up
    to 4 texels of 256 along tangent and binormal (0x408da0).
  - Reflection: `bg.dat` bent as on a sphere (0x407cd0), looked up by the turned normal's x
    and y, mixed with the picture by the picture's 4 bits of alpha (0x405960), × light.
  - Both: bumps, not lit, then twice the product with the reflection; or once, with `b`.
- Motion (0x401000): each frame turns by what the mouse dragged in the last frame, a quarter
  of a degree a pixel, so that letting go keeps it spinning (0x405a00). With Shift the turn
  is about the view's axis instead: 50 degrees times the sine of the angle the pointer went
  around the middle of the screen in that frame.
- The right button (0x404d50): each pixel upward makes the torus a fortieth larger (0.025 to
  2.25), or, with the light chosen, the highlight half a step of 255 brighter; the diffuse
  part is one and a half of the highlight, at most what the ambient 32 leaves of 255.
- The opening (0x4010e0, 0x4013e0, 0x402b80), until Space or Escape (0x402020):
  - `intro0`–`intro3.dat` are the quarters of a wall of bricks, 512 by 512, kept as heights
    (alpha and intensity: the picture's red, alpha 0x7f): the lower left and right, then
    the upper ones. Each is drawn over a quarter of the screen, clamped at its edges.
  - A light goes around the middle of the screen, half the screen's height away, a degree
    every 64 ms. The wall is its heights less the same heights two texels toward the light
    plus 0x7f, times a colour that runs from cyan to yellow and back in 512 such steps.
  - Forty lines at each edge are multiplied down to black, and a round glow (255 less
    255 times the distance over 128, 0x403ba0) half the screen's width across brightens
    what is under the light: destination plus destination times glow.
  - A pen follows 25 cubic curves through 100 points that 0x403390 sets for a screen of
    800 by 600 (they write "donut"), 5 pixels a frame, and presses a dent into the heights
    around it, 8 texels wide and 50 deep in the middle. At the end it goes again and puts
    the wall back, and so on in turn.
  - The Glide test library's console (0x408450, 0x4087c0; a font of 9 by 12 in the
    program at 0x4158f0, 14 letters a row) writes "press the space key to continue..." in
    capitals: one row of 40 letters from a tenth to half of the width, at 0.94 to 0.98 of
    the height, in dark blue (the screen's colours are ABGR).
  - E there switches on an editor of the pen's points (0x41a4c0: crosses at the points, a
    turning pointer, and the keys A, D, M, P, R and U).

## Differences from the original

- 60 steps a second [I: the original moves once a frame].
- What Control did with a letter is on the capital letter, in larger steps.
- Wide windows show more at the sides.
- The opening's light and colour start from the beginning of their rounds; the original
  takes them from the time since Windows started. A press of the pointer goes on from the
  opening as Space does. Its pen's speed is the one of a 640 by 480 screen.
- Help and information text (end of 0x404d50): the console covers the screen, 80 letters by
  40 rows. The information lines are on from the start, in dark red: frames a second, polygons
  drawn a frame (passes times the torus's), the torus's polygons, the screen's size and vsync;
  I adds a second line with the texture units, the passes (one more for the plain mode, one
  each for bumps and reflection, 0x4048b0) and which pictures are on, and a third press takes
  both away. H or F1 shows the help below them in dark green, with the current values. A
  character the font lacks shows its first letter, as the program's table leaves it.
  The port counts frames over each second of the wall clock; the program counted the time
  inside its frame function. Its M toggled between 640 by 480 and the size asked for on the
  command line; the help here names the window's size, and the U and V lines name what the
  port does (two units, the display's own vsync).
- Left out: the opening's point editor, and the fallback for one texture unit.

Not checked: side by side with the original, Safari, Firefox, phones, Windows, Intel Macs.

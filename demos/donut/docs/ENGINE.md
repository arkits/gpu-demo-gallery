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
- The opening (0x4010e0, 0x4013e0, 0x402b80), not ported: `intro0`–`intro3.dat` are four
  quarters of a 512 by 512 wall of bricks kept as heights. It is drawn embossed (the heights
  less the same heights moved by two texels toward a light that circles the screen once
  every 23 seconds), tinted with a colour running between cyan and yellow, with the top and
  bottom 40 lines fading to black, while a pen follows a spline through a table of points
  in the program and presses a round dent of 8 texels into the heights: it writes on the
  wall. Text comes from the Glide test library's console (a 9 by 12 font in the program,
  0x4158f0): "press the space key to continue...", the help and the information lines.
  [I: its drawing was read from the disassembly only in part.]

## Differences from the original

- 60 steps a second [I: the original moves once a frame].
- What Control did with a letter is on the capital letter, in larger steps.
- Wide windows show more at the sides.
- Left out: the opening with its pen, the help and information text, and the fallback for
  one texture unit.

Not checked: side by side with the original, Safari, Firefox, phones, Windows, Intel Macs.

# How Radeon's Ark works

`Radeon'sArk1.3.exe` runs ATI's radiATIon engine on Direct3D 7 behind a small layer that
looks like OpenGL (matrix stacks, `glRotate`, `gluPerspective` with near 1 and far 4000, 50
degrees). Addresses below are in it; it was decompiled and never run.

## The show

Launched plainly, the program goes straight to the flight (the title cards and the space
opening belong to `-loop` and to a space scene this build never loads): `music.wav` starts
and the camera follows `fly.pth`, fading in over the first second and out over the last. The
picture is 16:9, letterboxed. After the flight the original shows its menu of effect
samples; this port flies again.

## The world (`radiation.ati`, read by 0x4125f0)

The file is the world's structure as it lay in memory, then every array it points to in a
fixed order; pointers are meaningless and counts say how much follows. It holds 33 rooms of
0x448 bytes, 21 mirrors of 200 bytes each with its own copy of all 33 rooms already
reflected, and 346 textures (format, flags, offset, width, height and the names of the
pictures they came from) over one 82 MB block of pixels.

A room keeps its vertices in one blob, in 30 buckets by kind (offsets in words at 0x2c8);
each bucket's triangles are a list of 16-bit commands (offsets at 0x3c0): 0, 1 and 2 put a
texture on a stage, 3 draws that many indexed triangles, 4 sets a bump matrix, 5 ends. A
bucket's kind fixes its vertex format and its texture stages (0x4274c0, 0x428600, 0x424df0,
0x427b00): lit-in colours with one, two or three textures (a light map, a detail map),
decals, translucent surfaces, and chrome mapped by the reflection vector through a dual
paraboloid map (0x4249e0 builds its texture matrix). Culling is clockwise.

What is drawn (0x41627c) follows the portals: the camera's room, kept while the eye is in
its box (0x415cc6), then a walk of that room's portal tree (+0xa0, 0x41d080; nodes of six
portal, room and child slots) taking each room whose portal's four corners (the world's
+0x20 list) are not all outside one plane of the view (0x41cb70: behind the eye, past 4000,
the four sides). Those rooms are drawn in two passes, near to far each one's solid surfaces,
pools and tanks, then far to near the translucent ones; then the characters, room by room
seen: those placed in it, then the travelling ones now in it.

Mirrors are the camera room's list (+0xb4) of the world's 21. One is seen (0x418e30) when it
is not of kind 2, the eye is on its face and its four corners are in view; of its rooms, those
whose boxes are not beyond the eye's back, the far plane or the sides are drawn. What a mirror
shows (0x419090) is its rooms' backdrop without depth writes, the rooms themselves (cut by
planes through the eye and its corners when framed, kind 1) and the reflected characters.

Most mirrors go through one 1024 by 512 texture (0x6a04a0, on from the start: 0x440388 and
0x440370 are set unconditionally): first the floors (flag 0, +0xc 1), then every mirror of
flag 1, are drawn into it from the eye. A surface then reads it at its own place on the
screen (camera-space position through the projection, halved, flipped and biased, divided
by w). Floors draw bucket 28 opaque before the rooms, a bump map in stage 0 moving that
lookup in stage 1, then their own picture over it by Fresnel ((1 - v·n)² between the
mirror's alpha and one; ONE, SRCALPHA). Mirrors of flag 1 are laid after the characters:
bucket 25 adds the texture, bucket 26 its two pictures modulated plus the texture (ONE,
SRCALPHA). This is what keeps a reflection inside its own surface; the glass of the tanks
and the walls are such mirrors. The rest (flag 0, +0xc 0) are drawn as they are, with the
same Fresnel surface.

Bump maps are height maps (texture format 5) turned into du/dv on upload (0x42ac40): every
mip level's heights are the level above averaged two by two, and each level's du/dv come
from a wrapping 3x3 Sobel filter: the normal (-dh/dx, -dh/dy, 1) with heights a 255th,
normalised, U its y and V its x, times 127 over the level's number plus one, truncated.
Command 4 in a bucket's list turns stage 0's bump matrix: 0.04 times the rotation by the
angle of a direction's view-space x and y.

A character's room is state, not a lookup (+8, kept each frame by 0x415e91): it stays while
the first corner of the character's animated box (0x40ff70) is inside that room's box, ends
included, and only then is the first room holding the corner taken, or room 0. Rooms overlap
at doorways, so looking it up afresh each frame flickers reflections on and off as she walks.
The original's search reuses the characters' loop counter; the port keeps that quirk. It
replays the watch at 60 frames a second from the start when time goes back.

Exhibit tanks (a room's 0x120 records, 0x426490) are windows: what is behind is drawn
through the window's edges with the world bent by M · L · M⁻¹, where M is the window's frame
and L stretches depth by how square on the eye looks and shears it by the eye's slant. Two
layers of caustics are projected from above, scrolling with time, and stay set while the
tank's creatures are drawn (the character draw only sets stage 0), so they are tinted and
dappled by them too.

The ATI logo (world texture 2) is laid over everything in the lower left (0x41c43b): 15
hundredths of the picture wide, 14 over its aspect against the picture's high.

Pools (0x84 records) are height grids pulled by springs to their eight neighbours
(0x425430, a step a frame; two vertices are lifted at load to start the ripples), whose eye
ray is bent into the water and followed to the pool's floor or walls (0x425750).

## Paths (`.pth`, 0x41ee90)

A count, then each point's place and rotation (x, y, z, w), `c` after a point the path cuts
from. A point a second; a cut takes no time (`fly.pth`: 253 points, 29 cuts, 224 seconds).
Places and rotations are natural cubic splines over the points with eight more at each end
and around every cut; rotations are mapped to (x, y, z, 1 - w) / √(2 (1 - w)) for the spline
and back after. The view is the rotation, then the place undone.

## Characters (`obj.ini`, Proteus `.obj` and `.pan`)

`obj.ini` names each character's object and animation and whether it is seen in mirrors.
An object has bones with their rest matrices, materials (with their pictures) and meshes
that each blend at most four bones; an animation has its length in seconds and a matrix per
frame for the whole and for every bone, played by the flight's clock and lerped between
frames. A character lives in the tank whose box holds its first frame, else in its room.
They are lit by two white directional lights.

Version 2 animations carry events, (start, end, kind) in seconds: Noelle's three teleports
are each a fade out (0), a gap while she is moved (2, not drawn) and a fade in (1, played
backwards). Through a fade (0x40b770) the lights are halved, the second light's ambient rises
with the fade, the colour is doubled against the lit colour, and past halfway the body is
cut away by an alpha test against a noise texture (0x40a640: Perlin's reference `noise2`
seeded by `srand(0x15f)`, six octaves, fading towards the bottom rows). Its coordinates
(0x40ec40) go round the body and up it as it stands at frame 0, so she goes from the head
down.

## Checked against the original

The original was run under CrossOver and recorded through the whole flight; 37 moments were
compared side by side with the port. Wine fails to convert the textures' small mip levels to
DXT, so small or distant pictures (Noelle's hair) come out darker there than on a Radeon;
that difference is Wine's.

## Not ported

The menu of effect samples, and the options that switch features off.

# ATI Rage Dawning

[Play](https://dawning-port.pages.dev)

A port of *Rage Dawning*, the demo Futuremark made for ATI's Rage 128 in 1998 on Remedy's
Prism engine. Four chapters play to Cleofin's music: a desert canyon at dawn with a glowing
entity, rockfalls and a waterfall; a lake city in a crater; a tunnel where a liquid-metal
guardian takes shape and an Anubis guard walks; and a room of lasers where the Rage 128
card is unveiled.

The port reads the original `Dawning.ras` and does what `Dawning.exe` and `e2mfc.dll` do
with it: the chapter scripts and object lists, 3D Studio meshes mapped and coloured from
the Reality database files, the compiled VUE animations, per-vertex lighting by the
script's moving point lights, environment and phong mapping, vertex fog, skinning, morph
targets, the scripts' hides, fades, flashes, syncs and transitions, and the lens glows.
[docs/ENGINE.md](docs/ENGINE.md) has the findings and the choices made.

The particle systems (`.rps`: the entity's spark trail, smoke, rockfall, the card's
impact) follow the program's emitter and physics code, the point lights two of them
carry included; no frame of the original was at hand to compare them with. Not yet
ported: the educational mode.

## Running

Needs the demo's folder with `Dawning.ras` (the music is inside it).

    scripts/dev.sh run            # native, with the folder in data/ or DAWNING_DATA
    scripts/dev.sh web            # browser version on http://localhost:8080
    scripts/dev.sh check          # format, lints and tests
    scripts/dev.sh compare        # native, WebGPU and WebGL2 frames side by side

Keys: `l` the Rage logo, `r` restart, `m` mute, `Enter` full screen.

`scripts/deploy-cloudflare.sh` builds the browser version and publishes it to Cloudflare
Pages with the demo's files packed losslessly beside it.

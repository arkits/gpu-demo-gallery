#!/bin/sh
# Assembles dist/ from web/ and frames that the demos' own tests rendered (run
# `scripts/dev.sh compare` in each first). Images never enter Git.
set -eu
cd "$(dirname "$0")/.."
D=${DEMOS:-$PWD/demos}
# A port not yet moved into demos/ is still beside this repository.
at() { if [ -d "$D/$1" ]; then echo "$D/$1"; else echo "$PWD/../$1"; fi; }
mkdir -p dist/img/t
scratch=$(mktemp -d "$PWD/dist/img/.build.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
trap 'exit 1' HUP INT TERM
cp web/index.html dist/

# Publish the JPEG only after ffmpeg produces a frame. Keep the last good one
# if the source is missing, unreadable or too small for the expected crop.
convert_frame() {
  rm -f "$scratch/frame.jpg"
  ffmpeg -v error -y -i "$1" -vf "$3" -frames:v 1 -q:v "$4" "$scratch/frame.jpg" &&
    [ -s "$scratch/frame.jpg" ] && mv -f "$scratch/frame.jpg" "$2"
}

keep_or_skip() {
  if [ -f "dist/img/$1.jpg" ]; then
    echo "keep $1: $2, using existing image" >&2
  else
    echo "skip $1: $2 and no existing image" >&2
  fi
}

# make NAME SOURCE CROP. Some frames are pre-rendered by another session's
# `dev.sh compare`; when that PNG is absent, keep the image already in dist/img.
make() {
  src=$(at "${2%%/*}")/${2#*/}
  if [ -f "$src" ]; then
    convert_frame "$src" "dist/img/$1.jpg" "crop=$3,scale=1600:-2:flags=lanczos" 4 ||
      keep_or_skip "$1" "could not convert $2"
  elif [ ! -f "dist/img/$1.jpg" ]; then
    keep_or_skip "$1" "no source $2"
  fi
}
# shot REPOSITORY ARGUMENTS... renders a moment with the demo's own script.
# A sibling repo may be mid-edit and fail to render; in that case keep the
# frame already in dist/img instead of aborting the whole gallery build.
shot() {
  demo=$1; shift
  dir=$(at "$demo")
  out=$scratch/$demo.png
  if ! sh "$dir/scripts/dev.sh" shot "$@" "$out" >/dev/null 2>&1 || [ ! -s "$out" ]; then
    keep_or_skip "$demo" "render failed"
  else
    convert_frame "$out" "dist/img/$demo.jpg" "crop=$crop,scale=1600:-2:flags=lanczos" 4 ||
      keep_or_skip "$demo" "could not convert rendered frame"
  fi
  rm -f "$out"
}
crop=in_w:in_h
shot borg 10 123457
shot bubble 1 3p
shot lightning 2 " "
shot npr-hatching 1 1
shot natural-light 1 24
shot bear 1 5
shot double-cross 1 5.5
shot dangerous-curves 1 20
shot the-assassin 1 82
crop=800:768:224:0
shot grove 3 g8
crop=in_w:600:0:0
shot grass 6 ""
crop=in_w:468:0:300
shot pond 1.2 xxx
make donut donut/target/devtest/webgpu-show.png 640:640:192:64
make principles-of-shading principles-of-shading/target/devtest/native-15.png 720:768:304:0
make creature creature/target/devtest/native-a.png 1024:700:0:0
make car-paint car-paint/target/devtest/webgpu-chapter3.png 504:620:514:72
make pipe-dream pipedream/target/devtest/native-still.png 1024:768:0:0
make box-of-smoke box-of-smoke/target/devtest/native-s.png 840:768:150:0
crop=in_w:in_h
shot toy-soldier 3 2.1 0.05 1
shot crystal-ball 5 0 0 0
shot bugs 113 0 0 0
shot wolfman 8 0.8 -0.3 6
shot squid 5 0 0 0
shot chameleon 8 0.8 -0.3 1
shot tidepool 5 0 0 0
shot zoltar 5 0 0 1
shot dawn 28 0 0 -
shot timbury 5 0 0 -
shot clear-sailing 4 ""
shot ogre 20 0 0 -
shot mad-mod-mike 2 4 0 0 -
shot blobby-dancer 20 ''
shot light-scattering 30 ''
shot s3d-victory 6 ''
shot kyro-toon 10 ''
shot still-life 10 ''
shot kyro-energy 10 ''
shot parhelia-reef 30 ''
shot mga-g200 36 ''
shot dawning 40 ''
shot radeons-ark 40 ''
shot matrox-g400 63 ''
# Human Head: PRESET SECONDS.
shot human-head 0 0
# Cascades: PRESET FRAMES.
shot cascades 'sunset moss multistream' 900
# Supersonic Sled: SECONDS CAMERA (100 = automatic cameras), thrust held.
shot supersonic-sled 8 100
shot endless-city 0
# Design Garage: SCENE (256 path-traced iterations).
shot design-garage 'Scene 2'
# Stone Giant: SECONDS (the idle view after the loading screens).
shot stone-giant 30
shot gsync-pendulum 2.75
# Apollo 11: SECONDS into the opening camera sequence.
shot apollo-11 17
# Sushi ports: CHAPTER SECONDS.
shot chimp 1 20
shot crowd 1 20
shot subsurface-scattering 1 30
shot toy-shop 1 40
# Gas Station has no dev.sh; its example takes SECONDS OUT.png and reads data/.
out=$scratch/gas-station.png
if (cd "$(at gas-station)" && cargo run -q --release --example shot -- 20 "$out") >/dev/null 2>&1 && [ -s "$out" ]; then
  convert_frame "$out" dist/img/gas-station.jpg "scale=1600:-2:flags=lanczos" 4 ||
    keep_or_skip gas-station "could not convert rendered frame"
else
  keep_or_skip gas-station "render failed"
fi
crop=in_w:in_h
shot surf 4 ''
shot sixty-hertz 8 4r
shot demoroom 1 nnnnnn
shot atb-tv 3 ''
shot flip 1 3
shot grand-bleu 1 ''
shot racing 5 ''
shot valley-of-ra 0.3 o
shot wizards-tower 1 2
for demo in dolphin nature rachel island1 island2 island3 treasure-chest geoforms; do
  make "$demo" "radeon-8500/target/shots/$demo.png" in_w:in_h
done
# Grid and filmstrip thumbnails; the viewer loads the full frame.
for f in dist/img/*.jpg; do
  [ -f "$f" ] || continue
  t=dist/img/t/${f##*/}
  if [ ! "$t" -nt "$f" ]; then
    convert_frame "$f" "$t" "scale=720:-2:flags=lanczos" 5 ||
      echo "could not update thumbnail for ${f##*/}" >&2
  fi
done
echo '<!doctype html><title>Not found</title><p>Not found.' > dist/404.html
ls -l dist/img

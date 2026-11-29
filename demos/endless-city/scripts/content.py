#!/usr/bin/env python3
"""Prepare the original city resources for the Rust player."""
import argparse
import io
import mmap
from pathlib import Path, PurePosixPath
import struct
import zlib

from PIL import Image

TEXTURES = ("citytexture_00", "citytexture_01", "citytexture_02")
MODELS = (
    "lsystem.nma", "partslist.nma", "partslist_lights.nma", "parts.nma",
    "background.nma", "geo_parts.nmb.gz", "geo_background.nmb.gz",
    "basesliders_global_params.txt",
)
AUDIO = ("city_music_loop.mp3", "dronemachine02.mp3", "preload_dronemystery.mp3",
         "preload_dronesci-fi01.mp3", "preload_dronewind03.mp3")
MAP_SIZE = 256
CUBE_FACES = ((2, 1), (0, 1), (1, 0), (1, 2), (1, 1), (1, 3))


def archive(path):
    masks = [bytes(n ^ key for n in range(256)) for key in b"bogomojo"]
    with path.open("rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as buf:
        magic, count = struct.unpack_from("<II", buf)
        if magic != 0xFECAEFBE or count > len(buf) // 36:
            raise ValueError("Invalid EndlessCity.npk header")
        cursor = 8
        for _ in range(count):
            size, = struct.unpack_from("<I", buf, cursor)
            start = cursor + 4
            name = buf[start:start + size].decode("ascii").removeprefix("../")
            cursor = start + size
            _, offset, packed, unpacked = struct.unpack_from("<4Q", buf, cursor)
            cursor += 32
            if offset + packed > len(buf):
                raise ValueError(f"Invalid archive range for {name}")
            yield name, buf, offset, packed, unpacked, masks


def decode(buf, offset, packed, unpacked, masks):
    data = bytearray(buf[offset:offset + packed])
    for lane, mask in enumerate(masks):
        data[lane::8] = data[lane::8].translate(mask)
    result = zlib.decompress(data) if packed != unpacked else bytes(data)
    if len(result) != unpacked:
        raise ValueError("Archive member length did not match the directory")
    return result


def png(img):
    out = io.BytesIO()
    img.save(out, format="PNG", compress_level=6)
    return out.getvalue()


def write_pack(path, entries):
    with path.open("wb") as out:
        out.write(b"ECITY001")
        out.write(struct.pack("<I", len(entries)))
        for name, data in sorted(entries.items()):
            key = name.encode()
            out.write(struct.pack("<II", len(key), len(data)))
            out.write(key)
            out.write(data)


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("original", type=Path, help="Installer extraction containing EndlessCity.npk")
    args.add_argument("output", type=Path)
    args = args.parse_args()
    scene = {"models/lsystem.nma": (args.original / "models/lsystem.nma").read_bytes()}
    maps = {"norm": {}, "disp": {}}
    audio = {}
    for name, *member in archive(args.original / "EndlessCity.npk"):
        path = PurePosixPath(name)
        if path.parent == PurePosixPath("models") and path.name in MODELS:
            scene[name] = decode(*member)
        elif path.parent == PurePosixPath("audio") and path.name in AUDIO:
            audio[path.name] = decode(*member)
        elif path.parent == PurePosixPath("textures"):
            if path.suffix == ".dds" and path.stem.rsplit("_", 1)[-1] in maps:
                kind = path.stem.rsplit("_", 1)[-1]
                img = Image.open(io.BytesIO(decode(*member))).convert("RGBA")
                # Resize four independent data channels. Pillow's RGBA filter normally
                # premultiplies by alpha, which would damage the displacement vector.
                img = Image.merge("RGBA", [b.resize((MAP_SIZE, MAP_SIZE), Image.Resampling.BOX)
                                           for b in img.split()])
                maps[kind][path.stem] = png(img)
            elif path.stem in TEXTURES or path.name in ("cloud.tga", "car_color.dds"):
                scene[f"{path.stem}.png"] = png(Image.open(io.BytesIO(decode(*member))).convert("RGBA"))
            elif path.name in {
                f"city_skymap_{time}01_{layer}.tga"
                for time in ("day", "dusk") for layer in ("render", "diffuse", "spec40")
            }:
                img = Image.open(io.BytesIO(decode(*member))).convert("RGBA")
                edge = img.width // 3
                for face, (x, y) in enumerate(CUBE_FACES):
                    tile = img.crop((edge*x, edge*y, edge*(x+1), edge*(y+1)))
                    if face == 5:
                        tile = tile.rotate(180)
                    scene[f"{path.stem}/{face}.png"] = png(tile)
    missing = set(f"models/{name}" for name in MODELS) - scene.keys()
    if missing or len(audio) != len(AUDIO) or len(maps["norm"]) != 92 or len(maps["disp"]) != 92:
        raise ValueError(f"Incomplete demo content ({sorted(missing)}, {len(maps['norm'])} normal maps, "
                         f"{len(maps['disp'])} displacement maps)")
    args.output.mkdir(parents=True, exist_ok=True)
    write_pack(args.output / "scene.bin", scene)
    for kind, entries in maps.items():
        write_pack(args.output / f"{kind}.bin", entries)
    for name, data in audio.items():
        (args.output / name).write_bytes(data)


if __name__ == "__main__":
    main()

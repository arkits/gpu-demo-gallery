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
    "basesliders_global_params.txt", "basesliders_fs_params.txt", "basesliders_shape_params.txt",
)
AUDIO = ("city_music_loop.mp3", "dronemachine02.mp3", "preload_dronemystery.mp3",
         "preload_dronesci-fi01.mp3", "preload_dronewind03.mp3")
MAP_SIZE = 256
# REA 0x51e910, 0x645430, 0x4df1c0, applied to Pillow's top-down rows.
CUBE_FACES = (
    (2, 1, Image.Transpose.FLIP_LEFT_RIGHT),
    (0, 1, Image.Transpose.FLIP_LEFT_RIGHT),
    (1, 0, Image.Transpose.FLIP_TOP_BOTTOM),
    (1, 2, Image.Transpose.FLIP_TOP_BOTTOM),
    (1, 3, Image.Transpose.FLIP_TOP_BOTTOM),
    (1, 1, Image.Transpose.FLIP_LEFT_RIGHT),
)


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


def dds_tail(data):
    """Copy the authored mip chain starting at 256×256 without resampling BC blocks."""
    width, _, _, mip_count = struct.unpack_from("<4I", data, 16)
    expected = {b"DXT1": (2048, 8), b"DXT5": (1024, 16)}
    base, block_bytes = expected[data[84:88]]
    if width != base or mip_count != width.bit_length():
        raise ValueError("Unexpected original surface DDS layout")
    offset = 128
    while width > MAP_SIZE:
        offset += (width // 4) ** 2 * block_bytes
        width //= 2
    header = bytearray(data[:128])
    struct.pack_into("<III", header, 12, width, width, (width // 4) ** 2 * block_bytes)
    struct.pack_into("<I", header, 28, width.bit_length())
    return bytes(header) + data[offset:]


def save_detail(path, number, entries):
    name = f"detail-{number:02}.bin"
    write_pack(path / name, entries)
    return name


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
    args.output.mkdir(parents=True, exist_ok=True)
    detail_names = []
    detail = {}
    detail_size = 0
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
                raw = decode(*member)
                low = dds_tail(raw)
                img = Image.open(io.BytesIO(low)).convert("RGBA")
                maps[kind][path.stem] = png(img)
                maps[kind][path.stem + ".dds"] = low
                if detail_size + len(raw) > 22 * 1024 * 1024:
                    detail_names.append(save_detail(args.output, len(detail_names), detail))
                    detail.clear()
                    detail_size = 0
                detail[path.stem + ".dds"] = raw
                detail_size += len(raw)
            elif path.name == "noisevolume1.vol":
                scene[path.name] = decode(*member)
            elif path.name in ("logo.tga", "menu_flight_msg.tga"):
                # GUI images keep their stored orientation on screen.
                img = Image.open(io.BytesIO(decode(*member))).convert("RGBA")
                scene[f"ui/{path.stem}.png"] = png(img)
            elif path.stem in TEXTURES or path.name in ("cloud.tga", "car_color.dds", "noise.tga"):
                img = Image.open(io.BytesIO(decode(*member))).convert("RGBA")
                if path.suffix == ".tga":
                    # The original standalone TGA reader (0x6442b0) returns bottom-up rows.
                    img = img.transpose(Image.Transpose.FLIP_TOP_BOTTOM)
                scene[f"{path.stem}.png"] = png(img)
            elif path.name in {
                f"city_skymap_{time}01_{layer}.tga"
                for time in ("day", "dusk") for layer in ("render", "diffuse", "spec40")
            }:
                img = Image.open(io.BytesIO(decode(*member))).convert("RGBA")
                edge = img.width // 3
                for face, (x, y, orientation) in enumerate(CUBE_FACES):
                    tile = img.crop((edge*x, edge*y, edge*(x+1), edge*(y+1)))
                    scene[f"{path.stem}/{face}.png"] = png(tile.transpose(orientation))
    missing = set(f"models/{name}" for name in MODELS) - scene.keys()
    if missing or len(audio) != len(AUDIO) or len(maps["norm"]) != 184 or len(maps["disp"]) != 184:
        raise ValueError(f"Incomplete demo content ({sorted(missing)}, {len(maps['norm']) // 2} normal maps, "
                         f"{len(maps['disp']) // 2} displacement maps)")
    if detail:
        detail_names.append(save_detail(args.output, len(detail_names), detail))
    (args.output / "detail-parts.txt").write_text("\n".join(detail_names) + "\n")
    write_pack(args.output / "scene.bin", scene)
    for kind, entries in maps.items():
        write_pack(args.output / f"{kind}.bin", entries)
    for name, data in audio.items():
        (args.output / name).write_bytes(data)


if __name__ == "__main__":
    main()

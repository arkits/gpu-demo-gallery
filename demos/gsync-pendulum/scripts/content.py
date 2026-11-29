#!/usr/bin/env python3
"""Prepare the G-SYNC Pendulum 1.13 scene from NVIDIA's original demo.npk."""
import argparse
import io
import struct
import zlib
from pathlib import Path

from PIL import Image

MODELS = {
    "floorplane": ("ground",),
    "gazebo": ("roof", "columns", "floor"),
    "pendulum": ("hinge", "swing", "face"),
}
TEXTURES = {
    "marble": "marble.dds", "ao": "gazebo_ao.tga", "ground": "gray_ground.tga",
    "dirt": "gravelly_dirt_1024.dds", "sign": "sign1.tga", "vignette": "post/vignette.tga",
}


def extract(path, names):
    data = path.read_bytes()
    magic, count = struct.unpack_from("<II", data)
    if magic != 0xFECAEFBE or count > len(data) // 36:
        raise ValueError("Invalid Pendulum archive header")
    masks = [bytes(n ^ key for n in range(256)) for key in b"bogomojo"]
    cursor = 8
    assets = {}
    for _ in range(count):
        length, = struct.unpack_from("<I", data, cursor)
        start = cursor + 4
        name = data[start:start + length].decode("ascii").removeprefix("../")
        cursor = start + length
        _, offset, packed, size = struct.unpack_from("<4Q", data, cursor)
        cursor += 32
        if offset + packed > len(data):
            raise ValueError(f"Invalid archive range for {name}")
        if name not in names:
            continue
        raw = bytearray(data[offset:offset + packed])
        for lane, mask in enumerate(masks):
            raw[lane::8] = raw[lane::8].translate(mask)
        asset = zlib.decompress(raw) if packed != size else bytes(raw)
        if len(asset) != size:
            raise ValueError(f"Wrong decoded length for {name}")
        assets[name] = asset
    if missing := names - assets.keys():
        raise ValueError(f"Missing assets: {', '.join(sorted(missing))}")
    return assets


def mesh(raw, names):
    magic, version = struct.unpack_from("<2I", raw)
    if (magic, version) != (0xF00BA73D, 9):
        raise ValueError("Expected a Pendulum v9 mesh")
    offset = 48

    def words(count):
        nonlocal offset
        values = struct.unpack_from(f"<{count}I", raw, offset)
        offset += count * 4
        return values

    def take(size):
        nonlocal offset
        if offset + size > len(raw):
            raise ValueError("Truncated Pendulum mesh")
        block = raw[offset:offset + size]
        offset += size
        return block

    vertex_buffers = []
    for _ in range(words(1)[0]):
        count, fmt, flags, channels = words(4)
        if (fmt, flags, channels) != (20, 0, 5):
            raise ValueError("Unexpected vertex stream layout")
        for lane, (components, byte_offset) in enumerate(((3, 0), (3, 12), (3, 24), (3, 36), (2, 48))):
            if words(6) != (lane, 0, 11, components, byte_offset, 56):
                raise ValueError("Unexpected vertex declaration")
        size, = words(1)
        if size != count * 56:
            raise ValueError("Wrong vertex stream length")
        vertices = take(size)
        vertex_buffers.append(b"".join(
            vertices[i:i + 24] + vertices[i + 48:i + 56] for i in range(0, size, 56)
        ))
    index_buffers = []
    for _ in range(words(1)[0]):
        count, fmt, size = words(3)
        if fmt not in (4, 20) or size != count * (2 if fmt == 4 else 4):
            raise ValueError("Unexpected index stream layout")
        index_buffers.append(memoryview(take(size)).cast("H" if fmt == 4 else "I"))
    if words(1)[0] != len(names):
        raise ValueError("Unexpected submesh count")
    groups = []
    for name in names:
        draws, primitive, base, start, count, streams, vb, ib, length = words(9)
        take(length)  # material name, assigned to a render state in simplescene.nmb.gz
        if words(3)[0] != 1 or (draws, primitive, base, streams) != (1, 3, 0, 1):
            raise ValueError("Unexpected submesh draw")
        vb = max(0, vb - 1)  # Pendulum parts reference skeleton slots 1 and 2.
        vertices, indices = vertex_buffers[vb], index_buffers[ib]
        if start + count > len(indices) or count % 3:
            raise ValueError("Invalid triangle range")
        groups.append((name, vb, vertices, indices[start:start + count]))
    # The three matrices in the pendulum skeleton place its moving pivot at y=18.
    # The renderer applies that transform before generating the reflection.
    return groups


def prepare_meshes(assets, output):
    groups = []
    for model, names in MODELS.items():
        raw = assets[f"models/{model}.dmesh"]
        groups.extend((name, (model, vb), vertices, indices)
                      for name, vb, vertices, indices in mesh(raw, names))
    buffers = {}
    index_data = bytearray()
    ranges = []
    for name, key, vertices, indices in groups:
        if key not in buffers:
            buffers[key] = len(buffers), vertices
        slot, _ = buffers[key]
        start = len(index_data) // 4
        for i in indices:
            if i >= len(vertices) // 32:
                raise ValueError(f"Invalid vertex index in {name}")
            index_data.extend(struct.pack("<I", i))
        ranges.append((slot, start, len(indices)))
    with (output / "meshes.bin").open("wb") as file:
        file.write(b"PENDM001")
        file.write(struct.pack("<III", len(buffers), len(ranges), len(index_data)))
        for values in ranges:
            file.write(struct.pack("<III", *values))
        for _, vertices in buffers.values():
            file.write(struct.pack("<I", len(vertices)))
            file.write(vertices)
        file.write(index_data)


def texture_levels(path, data):
    if path.endswith(".dds"):
        height, width, _, _, count = struct.unpack_from("<5I", data, 12)
        if data[84:88] != b"DXT1" or count != max(width, height).bit_length():
            raise ValueError(f"Unexpected surface mip layout in {path}")
        offset = 128
        for _ in range(count):
            size = ((width + 3) // 4) * ((height + 3) // 4) * 8
            header = bytearray(data[:128])
            struct.pack_into("<III", header, 12, height, width, size)
            struct.pack_into("<I", header, 28, 1)
            yield Image.open(io.BytesIO(header + data[offset:offset + size])).convert("RGBA")
            offset += size
            width, height = max(width // 2, 1), max(height // 2, 1)
        if offset != len(data):
            raise ValueError(f"Invalid DDS size for {path}")
    else:
        image = Image.open(io.BytesIO(data)).convert("RGBA")
        # The original engine uploads TGA scanlines bottom-up.
        image = image.transpose(Image.Transpose.FLIP_TOP_BOTTOM)
        for _ in range(max(image.size).bit_length()):
            yield image
            image = image.resize(tuple(max(1, n // 2) for n in image.size), Image.Resampling.BOX)


def prepare_textures(assets, output):
    with (output / "textures.bin").open("wb") as file:
        file.write(b"PENDT001")
        for path in TEXTURES.values():
            levels = list(texture_levels(path, assets[f"textures/{path}"]))
            file.write(struct.pack("<I", len(levels)))
            for image in levels:
                encoded = io.BytesIO()
                image.save(encoded, "PNG", compress_level=6)
                data = encoded.getvalue()
                file.write(struct.pack("<I", len(data)))
                file.write(data)
        environment = assets["textures/environment/76a.dds"]
        if len(environment) != 4194416 or struct.unpack_from("<I", environment, 84)[0] != 113:
            raise ValueError("Expected the authored RGBA16F cube map")
        file.write(environment[128:])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help="Path to demo.npk")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    names = {f"models/{model}.dmesh" for model in MODELS}
    names.update(f"textures/{path}" for path in TEXTURES.values())
    names.add("textures/environment/76a.dds")
    assets = extract(args.archive, names)
    args.output.mkdir(parents=True, exist_ok=True)
    prepare_meshes(assets, args.output)
    prepare_textures(assets, args.output)


if __name__ == "__main__":
    main()

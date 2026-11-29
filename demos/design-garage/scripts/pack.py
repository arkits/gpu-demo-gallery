#!/usr/bin/env python3
"""xz-compress the baked content and split it under the 25 MiB Cloudflare Pages file limit.

    scripts/pack.py BAKE_DIR SITE_LOCAL_DIR
writes base-N.xz, m-<name>-N.xz, ui/, thumbs/ and assets.json.
"""
import hashlib, json, lzma, os, shutil, sys
from concurrent.futures import ProcessPoolExecutor

PART = 24 * 1024 * 1024


def xz(src):
    data = open(src, 'rb').read()
    return lzma.compress(data, preset=6, check=lzma.CHECK_CRC32)


def split(out, name, blob):
    n = 0
    for o in range(0, len(blob), PART):
        open(os.path.join(out, f'{name}-{n}.xz'), 'wb').write(blob[o:o + PART])
        n += 1
    return n


def main(bake, out):
    os.makedirs(out, exist_ok=True)
    for d in ('ui', 'thumbs'):
        shutil.rmtree(os.path.join(out, d), ignore_errors=True)
        shutil.copytree(os.path.join(bake, d), os.path.join(out, d))
    models = sorted(f for f in os.listdir(os.path.join(bake, 'models')) if f.endswith('.dgm'))
    srcs = [os.path.join(bake, 'base.pack')] + [os.path.join(bake, 'models', m) for m in models]
    with ProcessPoolExecutor() as ex:
        blobs = list(ex.map(xz, srcs))
    h = hashlib.sha1()
    for b in blobs:
        h.update(hashlib.sha1(b).digest())
    assets = {'version': h.hexdigest()[:10], 'base': split(out, 'base', blobs[0]), 'models': {}}
    for m, b in zip(models, blobs[1:]):
        path = m[:-len('.dgm')].replace('~', '/')
        name = 'm-' + path.split('/')[-1][:-len('.sbf')].lower().replace(' ', '_')
        assets['models'][path] = {'file': name, 'parts': split(out, name, b), 'bytes': len(b)}
    json.dump(assets, open(os.path.join(out, 'assets.json'), 'w'), indent=1)
    print(f"{sum(len(b) for b in blobs) / 1e6:.1f} MB in {sum(v['parts'] for v in assets['models'].values()) + assets['base']} parts")


if __name__ == "__main__":
    main(*sys.argv[1:])

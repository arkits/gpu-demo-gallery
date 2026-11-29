"""Stack a reference frame (window capture) above a port frame: cmp.py REF MINE OUT"""
import sys
from PIL import Image
import numpy as np
r = Image.open(sys.argv[1])
icc = r.info.get('icc_profile')
if icc:
    # Window captures carry the display's profile; compare in sRGB.
    import io
    from PIL import ImageCms
    r = ImageCms.profileToProfile(r.convert('RGB'), ImageCms.ImageCmsProfile(io.BytesIO(icc)), ImageCms.createProfile('sRGB'))
r = r.convert('RGB')
w, h = r.size
s = w / 1280
r = r.crop((0, int(h - 720 * s), w, h)).resize((1280, 720))
m = Image.open(sys.argv[2]).convert('RGB').resize((1280, 720))
out = Image.new('RGB', (1280, 1440))
out.paste(r, (0, 0))
out.paste(m, (0, 720))
out.resize((960, 1080)).save(sys.argv[3])
a = np.asarray(r).astype(float); b = np.asarray(m).astype(float)
print('mean ref', a.mean(axis=(0, 1)).round(1), 'port', b.mean(axis=(0, 1)).round(1), 'mae', abs(a - b).mean().round(2))

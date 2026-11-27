"""Make a manifest and split assets to fit Cloudflare Pages."""
import hashlib
import json
from pathlib import Path
import sys

archive = Path(sys.argv[1])
limit = 24 * 1024 * 1024
size = archive.stat().st_size
data = archive.read_bytes()
# Content-named parts: browsers may keep /local/* for a week.
tag = hashlib.sha256(data).hexdigest()[:12]
files = []
for index in range(max(1, (size + limit - 1) // limit)):
    part = archive.with_name(f"{archive.stem}-{tag}-{index:02}.part")
    part.write_bytes(data[index * limit:(index + 1) * limit])
    files.append(part.name)
out = archive.with_name("assets.json")
temp = out.with_suffix(".tmp")
temp.write_text(json.dumps({"size": size, "files": files}) + "\n")
temp.replace(out)

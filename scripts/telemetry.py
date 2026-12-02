#!/usr/bin/env python3
"""Copies scripts/telemetry.html into the gallery page and every demo page.

    scripts/telemetry.py          insert or refresh the block in each page
    scripts/telemetry.py --check  fail if a page is missing it or out of date

The block goes right after the viewport meta, before any module script, so its
import map applies. Each copy names its demo, which tags Sentry and PostHog.
"""
import re
import sys
from pathlib import Path

root = Path(__file__).resolve().parent.parent
template = (root / "scripts/telemetry.html").read_text()
block = re.compile(r"<!-- telemetry:.*?<!-- /telemetry -->\n", re.S)
anchor = re.compile(r'<meta name="viewport"[^>]*>\n')

pages = {"gallery": root / "web/index.html"}
pages |= {p.parent.parent.name: p for p in sorted(root.glob("demos/*/web/index.html"))}

check = "--check" in sys.argv
stale = []
for demo, page in pages.items():
    text = page.read_text()
    want = template.replace("{{DEMO}}", demo)
    if block.search(text):
        new = block.sub(lambda _: want, text, count=1)
    elif m := anchor.search(text):
        new = text[: m.end()] + want + text[m.end():]
    else:
        sys.exit(f"{page}: no viewport meta to put the block after")
    if new != text:
        stale.append(page.relative_to(root))
        if not check:
            page.write_text(new)

if check and stale:
    sys.exit("telemetry block missing or stale in:\n  " + "\n  ".join(map(str, stale)))
print(f"{len(stale)} of {len(pages)} pages {'stale' if check else 'updated'}")

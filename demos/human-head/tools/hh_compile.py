"""Compiles Human Head's Cg programs with the demo's own cg.dll (Cg 1.6.0011) under Unicorn, as
HumanHead.exe does at start: profile = cgGLGetLatestProfile (0x4975a0), which on the GeForce 8800
the demo was made for is gp4vp / gp4fp (NV_gpu_program4).

    python3 tools/hh_compile.py INSTALL OUT

Programs: every Shader of models/skin1.nmb and models/menu.nma (read by `cargo run --example
programs`), plus the viewer's built-in ones (`..\\shaders\\<name>.vp40|fp40`, 0x45ef40...).
OUT gets <file>.asm and index.json ("file|entry|profile" -> listing).
"""
import concurrent.futures as cf, json, os, subprocess, sys
here = os.path.abspath(os.path.dirname(__file__))
install, out = (os.path.abspath(a) for a in sys.argv[1:3])
bindir = os.path.join(install, 'bin')
os.makedirs(out, exist_ok=True)
listed = subprocess.run(['cargo', 'run', '-q', '--release', '--example', 'programs', '--', install],
                        cwd=os.path.join(here, '..'), check=True, capture_output=True, text=True).stdout
progs = [json.loads(l) for l in listed.splitlines() if l.strip()]
jobs, index = [], {}
def add(fn, entry, p):
    entry = entry or 'main'
    key = f"{fn}|{entry}|{p}"
    if key in index: return
    index[key] = fn.replace('\\', '/').split('/')[-1] + f".{entry}.{p}.asm"
    jobs.append((fn, entry, p, os.path.join(out, index[key])))
for s in progs:
    add(s['filename'], s['entry'], s['profile'])
for name, p in [('_scr.vp40', 'gp4vp'), ('_scr_tex.vp40', 'gp4vp'), ('_mvp.vp40', 'gp4vp'),
                ('_white.fp40', 'gp4fp'), ('_texture.fp40', 'gp4fp'),
                ('_color.fp40', 'gp4fp'), ('_tex_mod_color.fp40', 'gp4fp')]:
    if os.path.exists(os.path.join(install, 'shaders', name)):
        add('..\\shaders\\' + name, 'main', p)
def run(j):
    fn, entry, p, dst = j
    r = subprocess.run([sys.executable, os.path.join(here, 'cgdll_emu.py'), os.path.join(bindir, 'cg.dll'),
                        p, entry, fn, dst], capture_output=True, text=True, cwd=bindir)
    if r.returncode or not os.path.exists(dst) or b'!!' not in open(dst, 'rb').read():
        return (fn, entry, (r.stdout + r.stderr)[-600:])
with cf.ThreadPoolExecutor(8) as ex:
    bad = [b for b in ex.map(run, jobs) if b]
json.dump(index, open(os.path.join(out, 'index.json'), 'w'), indent=1)
print(len(index), 'programs,', len(bad), 'failed')
for b in bad: print(b)
sys.exit(1 if bad else 0)

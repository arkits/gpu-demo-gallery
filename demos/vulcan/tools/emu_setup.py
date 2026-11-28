"""Runs vulcan.exe's emitter and schedule setup (0x40a4ab..0x40c879, the tail of 0x40a000)
under Unicorn and prints what it builds as JSON: the emitters 0x408ea0 makes (type, transform
name, points, rate, size, fields written later, rate curves) and the demo object's lists.
    python3 emu_setup.py vulcan.exe > setup.json"""
import json, os, struct, sys
sys.path.insert(0, os.path.join(os.path.dirname(__file__), '..'))
from cgc_emu import Emu, STACK, STACK_SIZE
from unicorn import UC_HOOK_CODE, UcError
from unicorn.x86_const import UC_X86_REG_EAX, UC_X86_REG_ECX, UC_X86_REG_ESP, UC_X86_REG_EIP, UC_X86_REG_ESI, UC_X86_REG_EBX, UC_X86_REG_FPCW

START, END = 0x40a4ab, 0x40c867
exe = sys.argv[1]
Emu.patch_imports = lambda self: None  # this range calls no imports; some are by ordinal
e = Emu(exe, [])
uc = e.uc
DEMO = e.alloc(0x1000)
uc.mem_write(DEMO, b'\0' * 0x1000)
emitters = []
vec_sizes = {}


def u32(a): return struct.unpack('<I', uc.mem_read(a, 4))[0]
def f32(a): return struct.unpack('<f', uc.mem_read(a, 4))[0]
def arg(i): return u32(uc.reg_read(UC_X86_REG_ESP) + 4 + 4 * i)


def ret(value, argc):
    esp = uc.reg_read(UC_X86_REG_ESP)
    back = u32(esp)
    uc.reg_write(UC_X86_REG_EAX, value & 0xFFFFFFFF)
    uc.reg_write(UC_X86_REG_ESP, esp + 4 + 4 * argc)
    uc.reg_write(UC_X86_REG_EIP, back)


def push(vec, rec, size, count=1):
    begin, end = u32(vec + 4), u32(vec + 8)
    if begin == 0:
        begin = end = e.alloc(0x10000)
        uc.mem_write(vec + 4, struct.pack('<III', begin, end, begin + 0x10000))
    data = bytes(uc.mem_read(rec, size))
    for _ in range(count):
        uc.mem_write(end, data)
        end += size
    uc.mem_write(vec + 8, struct.pack('<I', end))
    vec_sizes[vec] = size


def items(vec, size):
    begin, end = u32(vec + 4), u32(vec + 8)
    return [bytes(uc.mem_read(a, size)) for a in range(begin, end, size)] if begin else []


def hook(uc, address, size, data):
    ecx = uc.reg_read(UC_X86_REG_ECX)
    if address == 0x409630:
        push(ecx, arg(0), 12); ret(0, 1)
    elif address == 0x4096c0:
        push(ecx, arg(0), 16); ret(0, 1)
    elif address == 0x409730:
        push(ecx, arg(0), 8); ret(0, 1)
    elif address == 0x408380:
        push(ecx, arg(2), 16, arg(1)); ret(0, 3)
    elif address == 0x408ea0:
        kind, vec, name, rate, size_ = arg(0), arg(1), e.cstr(arg(2)), arg(3), arg(4)
        obj = e.alloc(0x60)
        uc.mem_write(obj, b'\0' * 0x60)
        uc.mem_write(obj + 0x4c, struct.pack('<IIII', rate, 0x3f800000, size_, kind))
        pts = [struct.unpack('<3f', r) for r in items(vec, 12)]
        emitters.append({'obj': obj, 'type': kind, 'name': name.decode(), 'points': pts})
        ret(obj, 5)
    elif address == 0x410700:
        recs = items(arg(0), 16)
        p = e.alloc(16 * max(len(recs), 1))
        for i, r in enumerate(recs):
            uc.mem_write(p + 16 * i, r)
        uc.mem_write(ecx, struct.pack('<II', p, len(recs)))
        ret(0, 1)
    elif address == 0x4afebd:  # operator new
        n = arg(0); p = e.alloc(n); uc.mem_write(p, b'\0' * n); ret(p, 0)
    elif address == 0x4bf0ad:  # free
        ret(0, 0)


for a in (0x409630, 0x4096c0, 0x409730, 0x408380, 0x408ea0, 0x410700, 0x4afebd, 0x4bf0ad):
    uc.hook_add(UC_HOOK_CODE, hook, begin=a, end=a)
sp = STACK + STACK_SIZE // 2
uc.reg_write(UC_X86_REG_ESP, sp)
uc.reg_write(UC_X86_REG_ESI, DEMO)
uc.reg_write(UC_X86_REG_EBX, 0)
uc.reg_write(UC_X86_REG_FPCW, 0x027F)
try:
    uc.emu_start(START, END)
except UcError as err:
    print(f"emulation error {err} at {uc.reg_read(UC_X86_REG_EIP):#x}", file=sys.stderr)
    sys.exit(1)


def curve(holder):
    if not holder:
        return None
    p, n = u32(holder), u32(holder + 4)
    return [(struct.unpack('<d', bytes(uc.mem_read(p + 16 * i, 8)))[0], f32(p + 16 * i + 8)) for i in range(n)]


by_obj = {}
for m in emitters:
    o = m.pop('obj')
    m['rate'], m['f50'], m['size'] = f32(o + 0x4c), f32(o + 0x50), f32(o + 0x54)
    m['curve'] = curve(u32(o + 0x5c))
    by_obj[o] = len(by_obj)
out = {'emitters': emitters}
for off in (0x284, 0x288, 0x28c):
    out[f'emitter_{off:#x}'] = by_obj.get(u32(DEMO + off))
for off in (0x294, 0x298, 0x2a4):
    out[f'curve_{off:#x}'] = curve(u32(DEMO + off))
# The timed rate list (0x409730 into this+0x24): (rate, emitter).
out['timed'] = [(struct.unpack('<f', r[:4])[0], by_obj.get(struct.unpack('<I', r[4:])[0])) for r in items(DEMO + 0x24, 8)]
vecs = {hex(v - DEMO): s for v, s in vec_sizes.items() if DEMO <= v < DEMO + 0x1000}
out['demo_vectors'] = vecs
print(json.dumps(out, indent=1))

// D3D5 transformed-and-lit vertices (D3DTLVERTEX) with MODULATE texturing.
struct Uni {
    // viewport w, h, fog mode (0 none, 1 table EXP, 2 vertex), density
    view: vec4f,
    // fog colour (or clear colour)
    fog: vec4f,
};
@group(0) @binding(0) var<uniform> u: Uni;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct In {
    @location(0) pos: vec4f,
    @location(1) color: vec4f,
    @location(2) spec: vec4f,
    @location(3) uv: vec2f,
};
struct Out {
    @builtin(position) pos: vec4f,
    @location(0) color: vec4f,
    @location(1) fog: f32,
    @location(2) uv: vec2f,
};
struct OutFlat {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) color: vec4f,
    @location(1) fog: f32,
    @location(2) uv: vec2f,
};

fn place(p: vec4f) -> vec4f {
    // D3D pixel centres sit on integer coordinates.
    let x = (p.x + 0.5) / u.view.x * 2.0 - 1.0;
    let y = 1.0 - (p.y + 0.5) / u.view.y * 2.0;
    let w = 1.0 / max(p.w, 1e-30);
    return vec4f(x * w, y * w, p.z * w, w);
}

@vertex fn vs(i: In) -> Out {
    var o: Out;
    o.pos = place(i.pos);
    o.color = i.color;
    o.fog = i.spec.a;
    o.uv = i.uv;
    return o;
}
@vertex fn vs_flat(i: In) -> OutFlat {
    var o: OutFlat;
    o.pos = place(i.pos);
    o.color = i.color;
    o.fog = i.spec.a;
    o.uv = i.uv;
    return o;
}

fn shade(c: vec4f, fog: f32, uv: vec2f, z: f32) -> vec4f {
    let t = textureSample(tex, samp, uv);
    var o = c * t;
    if (u.view.z > 1.5) {
        o = vec4f(mix(u.fog.rgb, o.rgb, fog), o.a);
    } else if (u.view.z > 0.5) {
        let f = exp(-u.view.w * z);
        o = vec4f(mix(u.fog.rgb, o.rgb, f), o.a);
    }
    return o;
}
@fragment fn fs(i: Out) -> @location(0) vec4f {
    return shade(i.color, i.fog, i.uv, i.pos.z);
}
@fragment fn fs_flat(i: OutFlat) -> @location(0) vec4f {
    return shade(i.color, i.fog, i.uv, i.pos.z);
}

@vertex fn vs_clear(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 1.0, 1.0);
}
@fragment fn fs_clear() -> @location(0) vec4f {
    return vec4f(u.fog.rgb, 1.0);
}

struct Blit {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
};
@vertex fn vs_blit(@builtin(vertex_index) i: u32) -> Blit {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    var o: Blit;
    o.pos = vec4f(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2f(p.x, 1.0 - p.y);
    return o;
}
@fragment fn fs_blit(i: Blit) -> @location(0) vec4f {
    return textureSample(tex, samp, i.uv);
}

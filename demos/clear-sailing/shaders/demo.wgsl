// Clear Sailing's Cg programs (`shaders/*.vp30`, `*.fp30`), line by line in WGSL.
// Matrices arrive as rows in `params.v`, as Cg's `mul(M, v)` reads them. Texture
// coordinates the programs take from GL window space have t flipped (v = 1 - t), since
// rows of a wgpu picture run top to bottom. Each program lists its parameters.

fn row4(i: i32, p: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(dot(params.v[i], p), dot(params.v[i + 1], p), dot(params.v[i + 2], p), dot(params.v[i + 3], p));
}
// nvdemo_lib's vecMul: the upper 3x3 of a matrix times a vector.
fn vec_mul(i: i32, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(params.v[i].xyz, v), dot(params.v[i + 1].xyz, v), dot(params.v[i + 2].xyz, v));
}
// Cg's lit(): ambient, diffuse, specular.
fn lit(ndotl: f32, ndoth: f32, m: f32) -> vec4<f32> {
    let spec = select(0.0, pow(max(ndoth, 0.0), m), ndotl > 0.0 && ndoth > 0.0);
    return vec4<f32>(1.0, max(ndotl, 0.0), spec, 1.0);
}
// The bump maps' signed bytes, stored recentred on 128 (see demo.rs).
fn signed3(c: vec3<f32>) -> vec3<f32> {
    return (c * 255.0 - 128.0) / 127.0;
}
// Depth packed in three bytes by `white`.
fn unpack(c: vec4<f32>) -> f32 {
    return dot(c.xyz, vec3<f32>(1.0, 1.0 / 255.0, 1.0 / 65025.0));
}

// ---- blinnAmbientBumpCubemapShadow.vp30 ----------------------------------------
// 0-3 model, 4-7 viewProj, 8-11 viewProjWin_Target0 (u, v, depth, w), 12 objEyeVecIn,
// 13 in_fog, 14 fogNearFar, 15 lightingAmounts, 16 g_alphaBias, 17 worldLightDir.
// Vertices: position, color.xy TexCoord, uv0 normal, uv1 tangent, uv2 binormal.
@vertex
fn vship(i: In) -> V {
    var o: V;
    let world = row4(0, vec4<f32>(i.position.xyz, 1.0));
    o.uv0 = vec4<f32>(vec_mul(0, i.uv0.xyz), i.color.x);
    o.uv1 = vec4<f32>(vec_mul(0, i.uv1.xyz), i.color.y);
    o.uv2 = vec4<f32>(vec_mul(0, i.uv2.xyz), 0.0);
    o.uv3 = vec4<f32>(-vec_mul(0, params.v[12].xyz), 0.0);
    o.color = row4(8, world);
    o.clip = row4(4, world);
    return o;
}

// h1texcompare2D on GeForce FX: 1 where the stored depth is farther, filtered over the
// four nearest texels.
fn shadow_at(c: vec4<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(t3));
    let p = c.xy / c.w * size - 0.5;
    let base = floor(p);
    let f = p - base;
    let d = c.z / c.w;
    var s = vec4<f32>(0.0);
    for (var k = 0; k < 4; k++) {
        let o = vec2<i32>(k % 2, k / 2);
        let at = clamp(vec2<i32>(base) + o, vec2<i32>(0), vec2<i32>(size) - 1);
        s[k] = select(0.0, 1.0, d <= unpack(textureLoad(t3, at, 0)));
    }
    return mix(mix(s.x, s.y, f.x), mix(s.z, s.w, f.x), f.y);
}

struct Surf {
    norm: vec3<f32>,
    eyedir: vec3<f32>,
    shadow: f32,
    colormap: vec4<f32>,
    ambmap: vec3<f32>,
};

fn fog(color: vec3<f32>, wz: f32) -> vec3<f32> {
    let fognear = params.v[14].x;
    let fogfar = params.v[14].y;
    let fogfactor = clamp((wz - fognear) / (fogfar - fognear), 0.0, 1.0) * params.v[13].w;
    return fogfactor * params.v[13].xyz + (1.0 - fogfactor) * color;
}

// blinnAmbientBumpCubemapShadow.fp30 (bumpScale 10) and its Glow variant (no bump,
// yellow glow by the color map's alpha).
fn blinn(i: V, glow: bool) -> vec4<f32> {
    let uv = vec2<f32>(i.uv0.w, i.uv1.w);
    let amounts = params.v[15];
    let ambmap = textureSample(t2, s2, uv).rgb * amounts.w;
    let colormap = textureSample(t0, s0, uv);
    let bumpmap = signed3(textureSample(t1, s1, uv).bgr);
    let shadow = shadow_at(i.color);
    var norm = i.uv0.xyz;
    let eyedir = normalize(i.uv3.xyz);
    if (!glow) {
        norm += 10.0 * (bumpmap.x * i.uv1.xyz + bumpmap.y * i.uv2.xyz);
    }
    norm = normalize(norm);
    var refl = reflect(eyedir, norm);
    let v = vec3<f32>(-1.0, 1.0, -1.0);
    let skydiff = textureSample(cube, cube_s, v * norm).rgb * amounts.y;
    let skyspec = textureSample(cube2, cube2_s, v * refl).rgb * amounts.y;
    let sundir = params.v[17].xyz;
    let suncol = shadow * vec3<f32>(0.8, 0.6, 0.4) * amounts.x;
    refl = normalize(refl);
    let sunlit = lit(dot(norm, sundir), dot(refl, sundir), 10.0);
    let sundiff = sunlit.y * suncol;
    let sunspec = sunlit.z * suncol;
    let watercol = vec3<f32>(0.4, 0.4, 0.5) * amounts.z;
    let waterdiff = watercol * clamp(dot(norm, vec3<f32>(0.0, -1.0, 0.0)), 0.0, 1.0);
    let diffuse = skydiff + sundiff + waterdiff;
    let specular = 0.1 * skyspec + sunspec;
    var color = colormap.xyz * (ambmap + diffuse) + colormap.w * specular;
    if (glow) {
        color = colormap.w * vec3<f32>(1.0, 1.0, 0.2) + (1.0 - colormap.w) * color;
    }
    let out = fog(color, i.clip.z);
    let bias = params.v[16];
    var a = dot(out, out) * bias.y + bias.x;
    if (glow) {
        a = bias.x + (1.0 - bias.x) * colormap.w;
    }
    return vec4<f32>(out, a);
}

@fragment
fn ship(i: V) -> @location(0) vec4<f32> {
    return blinn(i, false);
}

@fragment
fn glow(i: V) -> @location(0) vec4<f32> {
    return blinn(i, true);
}

// sails.fp30: two-sided, bumpScale 5, light through the cloth, half as bright.
@fragment
fn sail(i: V, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let uv = vec2<f32>(i.uv0.w, i.uv1.w);
    let amounts = params.v[15];
    var ambmap = textureSample(t2, s2, uv).rgb;
    let colormap = textureSample(t0, s0, uv);
    let bumpmap = signed3(textureSample(t1, s1, uv).bgr);
    let shadow = shadow_at(i.color);
    var norm = i.uv0.xyz;
    let eyedir = normalize(i.uv3.xyz);
    if (dot(norm, eyedir) >= 0.0) {
        norm = -norm;
    }
    norm += 5.0 * (bumpmap.x * i.uv1.xyz + bumpmap.y * i.uv2.xyz);
    norm = normalize(norm);
    var refl = reflect(eyedir, norm);
    let v = vec3<f32>(-1.0, 1.0, -1.0);
    let skydiff = textureSample(cube, cube_s, v * norm).rgb * amounts.y;
    let skyspec = textureSample(cube2, cube2_s, v * refl).rgb * amounts.y;
    let sundir = params.v[17].xyz;
    let suncol = shadow * vec3<f32>(0.8, 0.6, 0.4) * amounts.x;
    refl = normalize(refl);
    var sundotnorm = dot(norm, sundir);
    if (sundotnorm < 0.0) {
        var vdotl = dot(eyedir, sundir);
        vdotl = vdotl * vdotl;
        vdotl = vdotl * vdotl;
        vdotl = vdotl * vdotl;
        sundotnorm *= -0.5 - 2.5 * vdotl;
    }
    let sunlit = lit(sundotnorm, dot(refl, sundir), 10.0);
    let sundiff = sunlit.y * suncol;
    let sunspec = sunlit.z * suncol;
    let watercol = vec3<f32>(0.4, 0.4, 0.5) * amounts.z;
    let waterdiff = watercol * clamp(dot(norm, vec3<f32>(0.0, -1.0, 0.0)), 0.0, 1.0);
    ambmap *= amounts.w;
    let diffuse = skydiff + sundiff + waterdiff;
    let specular = 0.1 * skyspec + sunspec;
    var color = colormap.xyz * (ambmap + diffuse) + colormap.w * specular;
    color *= 0.5;
    let out = fog(color, i.clip.z);
    let bias = params.v[16];
    return vec4<f32>(out, dot(out, out) * bias.y + bias.x);
}

// ---- _white.vp30 / _white.fp30: the shadow pass, depth packed into the color --------
// 0-3 modelViewProj (wgpu clip), 4 polygon offset (factor, units).
@vertex
fn vwhite(i: In) -> V {
    var o: V;
    o.clip = row4(0, vec4<f32>(i.position.xyz, 1.0));
    return o;
}

@fragment
fn white(i: V) -> @location(0) vec4<f32> {
    // glPolygonOffset(16, 16) of `polyOffsetParams`.
    let slope = max(abs(dpdx(i.clip.z)), abs(dpdy(i.clip.z)));
    let d = clamp(i.clip.z + params.v[4].x * slope + params.v[4].y / 16777216.0, 0.0, 1.0);
    let e = fract(min(d, 0.9999999) * vec3<f32>(1.0, 255.0, 65025.0));
    return vec4<f32>(e - e.yzz * vec3<f32>(1.0 / 255.0, 1.0 / 255.0, 0.0), 1.0);
}

// ---- _bkg.vp30 / _texcube.fp30: the sky ----------------------------------------
// 0-3 viewProj, 4 cameraPosition, 5 in_fog, 6 fogHeight.
// Vertices: cube corners; uv0 the texture direction.
@vertex
fn vsky(i: In) -> V {
    var o: V;
    o.clip = row4(0, vec4<f32>(i.position.xyz + params.v[4].xyz, 1.0));
    o.uv0 = i.uv0;
    return o;
}

@fragment
fn sky(i: V) -> @location(0) vec4<f32> {
    let tex = -i.uv0.xyz;
    let cubemap = textureSample(cube, cube_s, tex);
    let f = params.v[5].w * exp(-clamp(tex.y, 0.0, 1.0) * params.v[6].x);
    let rgb = cubemap.xyz * (1.0 - f) + f * params.v[5].xyz;
    return vec4<f32>(rgb, cubemap.x * cubemap.x);
}

// ---- ocean.vp30 / ocean.fp30 ------------------------------------------------
// 0-3 modelViewProj, 4 worldCamPos, 5 g_scaleBias, 6 bowsternz,
// 7-10 reflViewProj (u, v, -, w), 11 shipPlane, 12 in_fog, 13 fogNearFar.
// Vertices: position, uv0 normal, uv1.x chopiness.
@vertex
fn vocean(i: In) -> V {
    var o: V;
    let p = vec4<f32>(i.position.xyz, 1.0);
    o.clip = row4(0, p);
    o.uv0 = vec4<f32>(i.uv0.xyz, i.uv1.x);
    o.uv1 = vec4<f32>(p.xyz - params.v[4].xyz, 0.0);
    o.uv2 = vec4<f32>(p.xyz, 0.0);
    // baseCoord: where the vertex lands on screen, in the chopiness picture.
    let pc = o.clip.xyz / o.clip.w;
    let sb = params.v[5];
    o.color = vec4<f32>(sb.x * pc.x + sb.z, 1.0 - (sb.y * pc.y + sb.w), 0.0, 0.0);
    let bz = params.v[6].xy;
    let x = abs(p.x);
    var wake: vec4<f32>;
    wake.x = select(101.0, p.z + 3.0 * x - bz.x, p.z < bz.x - 30.0);
    wake.z = p.z + 5.0 * x - bz.y;
    wake.y = 1.0 * (100.0 - abs(wake.x)) / x;
    wake.w = 0.2 * (100.0 - abs(wake.z)) / x;
    o.uv3 = wake;
    return o;
}

fn distance_ray_plane(p: vec3<f32>, d: vec3<f32>, q: vec4<f32>) -> f32 {
    return -(dot(p, q.xyz) + q.w) / dot(d, q.xyz);
}

// t0 chopinessTex, t1 turbulenceTex, t2 noiseTex, t3 reflectionTex, cube skyTex.
@fragment
fn ocean(i: V) -> @location(0) vec4<f32> {
    let water_col = vec3<f32>(0.0, 0.1, 0.15);
    var norm = i.uv0.xyz;
    let eyedir = -normalize(i.uv1.xyz);
    let world = i.uv2.xyz;
    var noise = textureSample(t2, s2, 0.0005 * world.xz).rgb;
    noise = 2.0 * noise - 1.0;
    norm = normalize(norm + noise);
    var refl_dir = eyedir - 2.0 * dot(norm, eyedir) * norm;
    let plane = params.v[11];
    let dist = distance_ray_plane(world, refl_dir, plane);
    let refl_pos = world + dist * refl_dir;
    let r = row4(7, vec4<f32>(refl_pos, 1.0));
    var ship_col = textureSample(t3, s3, r.xy / r.w);
    let dist2d = dist * sqrt(refl_dir.x * refl_dir.x + refl_dir.z * refl_dir.z);
    if (dist2d > 500.0) {
        ship_col.w = 0.0;
    } else {
        ship_col.w *= clamp(1.5 + dist2d / 5000.0, 0.0, 1.0);
    }
    ship_col.w = 4.0 * ship_col.w * ship_col.w;
    refl_dir.y = -refl_dir.y;
    var sky_col = textureSample(cube, cube_s, refl_dir).rgb;
    sky_col = ship_col.w * ship_col.xyz + clamp(1.0 - ship_col.w, 0.0, 1.0) * sky_col;
    let c = dot(norm, eyedir);
    var rr = 1.0 - clamp(c, 0.0, 1.0);
    rr = 0.5 * rr;
    let water = rr * sky_col + (1.0 - rr) * water_col;
    let bc = i.color.xy;
    var chop = textureSample(t0, s0, bc).r;
    let c0 = textureSample(t0, s0, bc + vec2<f32>(0.002, 0.0)).r;
    let c1 = textureSample(t0, s0, bc + vec2<f32>(-0.002, 0.0)).r;
    let c2 = textureSample(t0, s0, bc + vec2<f32>(0.0, -0.002)).r;
    let c3 = textureSample(t0, s0, bc + vec2<f32>(0.0, 0.002)).r;
    chop = 0.2 * (chop + c0 + c1 + c2 + c3);
    let wake = i.uv3;
    if (abs(wake.x) < 100.0) {
        chop += clamp(wake.y, 0.0, 1.0);
    } else if (abs(wake.z) < 100.0) {
        chop += clamp(wake.w, 0.0, 1.0);
    }
    let t = textureSample(t1, s1, 0.001 * world.xz).r;
    chop = chop * t;
    let color = chop + (1.0 - chop) * water;
    let fognear = params.v[13].x;
    let fogfar = params.v[13].y;
    let fogfactor = clamp((i.clip.z - fognear) / (fogfar - fognear), 0.0, 1.0) * params.v[12].w;
    let out = fogfactor * params.v[12].xyz + (1.0 - fogfactor) * color;
    return vec4<f32>(out, dot(out, out) - 2.0);
}

// ---- choppy_ocean.vp30 / .fp30: the chop, carried from frame to frame -----------
// 0-3 modelViewProj, 4-7 prevModelViewProj (GL clip). t0 the last frame's chop.
@vertex
fn vchop(i: In) -> V {
    var o: V;
    let p = vec4<f32>(i.position.xyz, 1.0);
    o.clip = row4(0, p);
    o.uv0 = vec4<f32>(i.uv1.x, 0.0, 0.0, 0.0);
    let prev = row4(4, p);
    let pp = prev / prev.w;
    o.uv1 = vec4<f32>(0.5 * pp.x + 0.5, 1.0 - (0.5 * pp.y + 0.5), 0.0, 0.0);
    return o;
}

@fragment
fn chop(i: V) -> @location(0) vec4<f32> {
    // The listing's offsets are 1/256 in integers: zero, so five equal samples.
    let c = textureSample(t0, s0, i.uv1.xy).r;
    let v = 0.5 * clamp(0.1 * i.uv0.x, 0.0, 1.0) + 0.9 * c;
    return vec4<f32>(v, v, v, 1.0);
}

// ---- rope.vp30 / rope.fp30 ----------------------------------------------------
// 0-3 modelViewProj, 4-7 modelView, 8 ropeColor.
@vertex
fn vrope(i: In) -> V {
    var o: V;
    let p = vec4<f32>(i.position.xyz, 1.0);
    o.clip = row4(0, p);
    let eye = row4(4, p);
    o.uv0 = vec4<f32>(1000.0 / abs(eye.z), 0.0, 0.0, 0.0);
    return o;
}

@fragment
fn rope(i: V) -> @location(0) vec4<f32> {
    let c = params.v[8].x;
    return vec4<f32>(c, c, c, i.uv0.x);
}

// ---- smoke and spray: point sprites as instanced quads ------------------------
// 0-3 modelViewProj, 4-7 modelView, 8 (smokeSize, smokeGrow, smokeAge, pixel height),
// 9 viewport (w, h). Instance: uv0 (position, age). Mesh: a unit quad in color.xy.
fn sprite(i: In, size_px: f32) -> vec4<f32> {
    let c = row4(0, vec4<f32>(i.uv0.xyz, 1.0));
    let px = vec2<f32>(size_px, size_px) / params.v[9].xy * 2.0 * c.w;
    return vec4<f32>(c.xy + (i.color.xy - 0.5) * vec2<f32>(px.x, px.y), c.z, c.w);
}

struct InI {
    @location(0) position: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(6) at: vec4<f32>,
};

@vertex
fn vsmoke(q: InI) -> V {
    var o: V;
    let p = vec4<f32>(q.at.xyz, 1.0);
    let eye = row4(4, p);
    let age = q.at.w / params.v[8].z;
    let size = (params.v[8].x + params.v[8].y * smoothstep(0.0, 1.0, age)) / abs(eye.z);
    let c = row4(0, p);
    // GL point size is in pixels of the target, capped by the card.
    let s = min(size, 63.0) / params.v[9].xy * 2.0 * c.w;
    o.clip = vec4<f32>(c.xy + (q.color.xy - 0.5) * s * vec2<f32>(1.0, -1.0), c.z, c.w);
    o.uv0 = vec4<f32>(q.color.x, q.color.y, age, 0.0);
    return o;
}

// smoke.fp30 with the 3D picture as a strip of 128 slices (t0, 16 across).
fn smoke3d(p: vec3<f32>) -> f32 {
    let z = clamp(p.z, 0.0, 1.0) * 128.0 - 0.5;
    let k0 = clamp(floor(z), 0.0, 127.0);
    let k1 = min(k0 + 1.0, 127.0);
    let f = clamp(z - k0, 0.0, 1.0);
    let cell = vec2<f32>(1.0 / 16.0, 1.0 / 8.0);
    let inset = clamp(p.xy, vec2<f32>(0.5 / 128.0), vec2<f32>(127.5 / 128.0)) * cell;
    let a = textureSample(t0, s0, vec2<f32>(k0 % 16.0, floor(k0 / 16.0)) * cell + inset).r;
    let b = textureSample(t0, s0, vec2<f32>(k1 % 16.0, floor(k1 / 16.0)) * cell + inset).r;
    return mix(a, b, f);
}

@fragment
fn smoke(i: V) -> @location(0) vec4<f32> {
    let color = smoke3d(vec3<f32>(i.uv0.xy, i.uv0.z));
    var out = vec4<f32>(color) * (1.0 - i.uv0.z);
    let w = 1.0 - i.uv0.y;
    return vec4<f32>(w, w, w, out.w);
}

@vertex
fn vspray(q: InI) -> V {
    var o: V;
    let p = vec4<f32>(q.at.xyz, 1.0);
    let eye = row4(4, p);
    let sat_age = clamp(q.at.w * 0.107 * 10.0, 0.0, 1.0);
    let size = (30000.0 * sat_age * 5.0 * 0.194) / abs(eye.z);
    let c = row4(0, p);
    let s = min(size, 63.0) / params.v[9].xy * 2.0 * c.w;
    o.clip = vec4<f32>(c.xy + (q.color.xy - 0.5) * s * vec2<f32>(1.0, -1.0), c.z, c.w);
    o.uv0 = vec4<f32>(q.color.xy, 0.0, 0.0);
    return o;
}

@fragment
fn spray(i: V) -> @location(0) vec4<f32> {
    let t = textureSample(t0, s0, i.uv0.xy);
    return vec4<f32>(t.xyz, 0.237 * t.w);
}

// splinters.fp30 for the floating debris; 0-3 modelViewProj.
@fragment
fn splinters(i: V) -> @location(0) vec4<f32> {
    return vec4<f32>(51.0 / 255.0, 22.0 / 255.0, 17.0 / 255.0, 0.0);
}

// ---- the HDR chain (rect.vp30 quads) ------------------------------------------
// blurxAlphaMul.fp30: 9 taps across, each weighted by its alpha. 0 (w, h, 1/w, 1/h).
@fragment
fn blurx(i: V) -> @location(0) vec4<f32> {
    let dx = vec2<f32>(params.v[0].z, 0.0);
    let tc = i.clip.xy * params.v[0].zw;
    var taps = array<f32, 5>(70.0, 56.0, 28.0, 8.0, 1.0);
    let c = 2.0 * textureSample(t0, s0, tc);
    var sum = taps[0] * c.xyz * c.w;
    for (var k = 1; k < 5; k++) {
        let l = 2.0 * textureSample(t0, s0, tc - f32(k) * dx);
        let r = 2.0 * textureSample(t0, s0, tc + f32(k) * dx);
        sum += taps[k] * (l.xyz * l.w + r.xyz * r.w);
    }
    return vec4<f32>(sum / 256.0, 1.0);
}

// blury.fp30: 5 taps down.
@fragment
fn blury(i: V) -> @location(0) vec4<f32> {
    let dy = vec2<f32>(0.0, params.v[0].w);
    let tc = i.clip.xy * params.v[0].zw;
    let c = textureSample(t0, s0, tc).rgb;
    let l1 = textureSample(t0, s0, tc - dy).rgb;
    let l2 = textureSample(t0, s0, tc - 2.0 * dy).rgb;
    let r1 = textureSample(t0, s0, tc + dy).rgb;
    let r2 = textureSample(t0, s0, tc + 2.0 * dy).rgb;
    return vec4<f32>((6.0 * c + 4.0 * (l1 + r1) + (l2 + r2)) / 16.0, 1.0);
}

// comp.fp30: the scene and 3/4 of the glow, screened. t0 glow, t1 scene.
@fragment
fn comp(i: V) -> @location(0) vec4<f32> {
    let tc = i.clip.xy * params.v[0].zw;
    let scene = textureSample(t1, s1, tc).rgb;
    let hdr = 0.75 * textureSample(t0, s0, tc).rgb;
    return vec4<f32>(scene + hdr - scene * hdr, 1.0);
}

// Without HDR the scene picture goes to the window as it is.
@fragment
fn copy(i: V) -> @location(0) vec4<f32> {
    let tc = i.clip.xy * params.v[0].zw;
    return vec4<f32>(textureSample(t1, s1, tc).rgb, 1.0);
}

// Menu pictures: color.xy texture coordinates; params 0 tint.
@fragment
fn ui(i: V) -> @location(0) vec4<f32> {
    return textureSample(t0, s0, i.uv0.xy) * params.v[0];
}

// Design Garage post processing, ported from the Cg resources in DesignGarage.exe:
// :/programs/sampleDeposition.cg (running average of OptiX launches), :/programs/tonemap.cg
// (bloom and Yxy tone mapping), :/programs/fxaa.cg (FXAA 3.11 PC extreme quality).
// Textures hold rows in OpenGL order (row 0 = bottom), like the original FBOs; only the final
// pass flips to the top-down swap chain.

struct Post {
  exposure: f32,      // fExposureLevel = 10^(exposure - 2.2)
  bloom: f32,         // BloomFrac
  vignetting: f32,
  inv_gamma: f32,
  tonemap: u32,       // EnableToneMapping
  iteration: f32,     // iterationIndex of the deposition
  src_w: u32, src_h: u32,
  dst_w: u32, dst_h: u32,
  flip: u32,          // 1 when drawing to the (top-down) screen
  pad: u32,
}

@group(0) @binding(0) var<uniform> P: Post;
@group(0) @binding(1) var<storage, read> deposits: array<vec4<f32>>;
@group(0) @binding(2) var tex_a: texture_2d<f32>;
@group(0) @binding(3) var tex_b: texture_2d<f32>;
@group(0) @binding(4) var lin: sampler;

struct VsOut { @builtin(position) pos: vec4<f32>, @location(0) tex: vec2<f32> }

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VsOut {
  let x = f32((i << 1u) & 2u);
  let y = f32(i & 2u);
  var o: VsOut;
  o.pos = vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
  // OpenGL texture coordinates: (0,0) bottom left.
  o.tex = vec2<f32>(x, y);
  return o;
}

// Texture coordinate of this fragment in OpenGL convention.
fn gl_tex(frag: vec4<f32>, w: u32, h: u32) -> vec2<f32> {
  let u = frag.x / f32(w);
  var v = frag.y / f32(h);
  if (P.flip == 1u) { v = 1.0 - v; }
  return vec2<f32>(u, v);
}

fn load_clamped(t: texture_2d<f32>, p: vec2<i32>) -> vec4<f32> {
  let s = vec2<i32>(textureDimensions(t));
  // Rows are stored top-down in the WebGPU texture; texel row r holds OpenGL row r too, the
  // render passes write fragment y = row.
  return textureLoad(t, clamp(p, vec2<i32>(0), s - 1), 0);
}

// GL_LINEAR + GL_CLAMP_TO_EDGE sampling of an RGBA32F texture.
fn tex2d_linear(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
  let s = vec2<f32>(textureDimensions(t));
  let p = uv * s - 0.5;
  let f = floor(p);
  let a = p - f;
  let i = vec2<i32>(f);
  let c00 = load_clamped(t, i);
  let c10 = load_clamped(t, i + vec2<i32>(1, 0));
  let c01 = load_clamped(t, i + vec2<i32>(0, 1));
  let c11 = load_clamped(t, i + vec2<i32>(1, 1));
  return mix(mix(c00, c10, a.x), mix(c01, c11, a.x), a.y);
}

fn isfinite3(v: vec4<f32>) -> bool {
  let m = bitcast<f32>(0x7f7fffffu);
  return abs(v.x) <= m && abs(v.y) <= m && abs(v.z) <= m;
}

// sampleDeposition.cg main(): fragment (x, y) of the accumulation target = launch (x, y).
@fragment
fn deposit(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
  let p = vec2<i32>(frag.xy);
  var result = deposits[u32(p.y) * P.src_w + u32(p.x)];
  if (!isfinite3(result)) {
    if (P.iteration > 0.0) { result = load_clamped(tex_a, p); } else { result = vec4<f32>(0.0, 0.0, 0.0, 1.0); }
  }
  if (P.iteration > 0.0) {
    let a = 1.0 / (P.iteration + 1.0);
    let b = P.iteration * a;
    result = a * result + b * load_clamped(tex_a, p);
  }
  return result;
}

const PixelWeight = array<f32, 9>(0.159576912, 0.147308056, 0.115876621, 0.077674422, 0.044368334, 0.021596387, 0.008957812, 0.003166181, 0.000953635);

@fragment
fn bloom_x(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
  let tex = frag.xy / vec2<f32>(textureDimensions(tex_a));
  let inv_w = 1.0 / f32(textureDimensions(tex_a).x);
  var color = tex2d_linear(tex_a, tex) * PixelWeight[0];
  for (var i = 1; i < 9; i++) {
    let o = vec2<f32>(inv_w * f32(i), 0.0);
    color += tex2d_linear(tex_a, tex + o) * PixelWeight[i];
    color += tex2d_linear(tex_a, tex - o) * PixelWeight[i];
  }
  return color;
}

fn rgb2Yxy(rgb: vec3<f32>) -> vec3<f32> {
  let X = dot(rgb, vec3<f32>(0.4124, 0.3576, 0.1805));
  let Y = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
  let Z = dot(rgb, vec3<f32>(0.0193, 0.1192, 0.9505));
  return vec3<f32>(Y, X / (X + Y + Z), Y / (X + Y + Z));
}

fn Yxy2rgb(Yxy: vec3<f32>) -> vec3<f32> {
  let xyz = vec3<f32>(Yxy.y * (Yxy.x / Yxy.z), Yxy.x, (1.0 - Yxy.y - Yxy.z) * (Yxy.x / Yxy.z));
  return vec3<f32>(dot(xyz, vec3<f32>(3.2410, -1.5374, -0.4986)), dot(xyz, vec3<f32>(-0.9692, 1.8760, 0.0416)), dot(xyz, vec3<f32>(0.0556, -0.2040, 1.0570)));
}

// tonemap.cg fragment(): tex_a = accumulated image, tex_b = horizontal bloom.
@fragment
fn tonemap(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
  let tex = gl_tex(frag, P.dst_w, P.dst_h);
  let original = tex2d_linear(tex_a, tex);
  let inv_h = 1.0 / f32(textureDimensions(tex_b).y);
  var blurred = tex2d_linear(tex_b, tex) * PixelWeight[0];
  for (var i = 1; i < 9; i++) {
    let o = vec2<f32>(0.0, inv_h * f32(i));
    blurred += tex2d_linear(tex_b, tex + o) * PixelWeight[i];
    blurred += tex2d_linear(tex_b, tex - o) * PixelWeight[i];
  }
  let bloomed = P.bloom * blurred + (1.0 - P.bloom) * original;
  let bY = rgb2Yxy(bloomed.xyz);
  let scaled_Y = bY.x * P.exposure;
  var mapped_Y = scaled_Y;
  if (P.tonemap != 0u) { mapped_Y = scaled_Y / (scaled_Y + 1.0); }
  var mapped_rgb = Yxy2rgb(vec3<f32>(mapped_Y, bY.y, bY.z));
  let d = vec2<f32>(0.5, 0.5) - tex;
  let vign = 1.0 - P.vignetting * dot(d, d) * 2.0;
  // DETECT_NANS: NaN shows cyan, Inf yellow.
  let o = original;
  if (o.x != o.x || o.y != o.y || o.z != o.z || o.w != o.w) { mapped_rgb = vec3<f32>(0.0, 1.0, 1.0); }
  else if (!isfinite3(o) || abs(o.w) > bitcast<f32>(0x7f7fffffu)) { mapped_rgb = vec3<f32>(1.0, 1.0, 0.0); }
  return vec4<f32>(vign * pow(max(mapped_rgb, vec3<f32>(0.0)), vec3<f32>(P.inv_gamma)), 1.0);
}

// fxaa.cg fragmentFXAA (FXAA 3.11 PC, extreme quality), tex_a = tone mapped RGBA8.
fn FxaaTexTop(p: vec2<f32>) -> vec4<f32> { return textureSampleLevel(tex_a, lin, p, 0.0); }
fn FxaaLuma(rgba: vec4<f32>) -> f32 { return rgba.y; }
fn FxaaTexOff(p: vec2<f32>, o: vec2<f32>, r: vec2<f32>) -> vec4<f32> { return FxaaTexTop(p + o * r); }

const QP = array<f32, 12>(1.0, 1.0, 1.0, 1.0, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0, 4.0, 8.0);

@fragment
fn fxaa(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
  let tex = gl_tex(frag, P.dst_w, P.dst_h);
  let rcp = 1.0 / vec2<f32>(textureDimensions(tex_a));
  let fxaaQualitySubpix = 0.75;
  let fxaaQualityEdgeThreshold = 0.125;
  var posM = tex;
  let rgbyM = FxaaTexTop(posM);
  let lumaM = rgbyM.y;
  var lumaS = FxaaLuma(FxaaTexOff(posM, vec2<f32>(0.0, 1.0), rcp));
  let lumaE = FxaaLuma(FxaaTexOff(posM, vec2<f32>(1.0, 0.0), rcp));
  var lumaN = FxaaLuma(FxaaTexOff(posM, vec2<f32>(0.0, -1.0), rcp));
  let lumaW = FxaaLuma(FxaaTexOff(posM, vec2<f32>(-1.0, 0.0), rcp));
  let maxSM = max(lumaS, lumaM); let minSM = min(lumaS, lumaM);
  let maxESM = max(lumaE, maxSM); let minESM = min(lumaE, minSM);
  let maxWN = max(lumaN, lumaW); let minWN = min(lumaN, lumaW);
  let rangeMax = max(maxWN, maxESM); let rangeMin = min(minWN, minESM);
  let range = rangeMax - rangeMin;
  let lumaNW = FxaaLuma(FxaaTexOff(posM, vec2<f32>(-1.0, -1.0), rcp));
  let lumaSE = FxaaLuma(FxaaTexOff(posM, vec2<f32>(1.0, 1.0), rcp));
  let lumaNE = FxaaLuma(FxaaTexOff(posM, vec2<f32>(1.0, -1.0), rcp));
  let lumaSW = FxaaLuma(FxaaTexOff(posM, vec2<f32>(-1.0, 1.0), rcp));
  let lumaNS = lumaN + lumaS; let lumaWE = lumaW + lumaE;
  let subpixRcpRange = 1.0 / range;
  let subpixNSWE = lumaNS + lumaWE;
  let edgeHorz1 = (-2.0 * lumaM) + lumaNS;
  let edgeVert1 = (-2.0 * lumaM) + lumaWE;
  let lumaNESE = lumaNE + lumaSE; let lumaNWNE = lumaNW + lumaNE;
  let edgeHorz2 = (-2.0 * lumaE) + lumaNESE;
  let edgeVert2 = (-2.0 * lumaN) + lumaNWNE;
  let lumaNWSW = lumaNW + lumaSW; let lumaSWSE = lumaSW + lumaSE;
  let edgeHorz4 = (abs(edgeHorz1) * 2.0) + abs(edgeHorz2);
  let edgeVert4 = (abs(edgeVert1) * 2.0) + abs(edgeVert2);
  let edgeHorz3 = (-2.0 * lumaW) + lumaNWSW;
  let edgeVert3 = (-2.0 * lumaS) + lumaSWSE;
  let edgeHorz = abs(edgeHorz3) + edgeHorz4;
  let edgeVert = abs(edgeVert3) + edgeVert4;
  let subpixNWSWNESE = lumaNWSW + lumaNESE;
  var lengthSign = rcp.x;
  let horzSpan = edgeHorz >= edgeVert;
  let subpixA = subpixNSWE * 2.0 + subpixNWSWNESE;
  if (!horzSpan) { lumaN = lumaW; lumaS = lumaE; }
  if (horzSpan) { lengthSign = rcp.y; }
  let subpixB = (subpixA * (1.0 / 12.0)) - lumaM;
  let gradientN = lumaN - lumaM; let gradientS = lumaS - lumaM;
  var lumaNN = lumaN + lumaM; let lumaSS = lumaS + lumaM;
  let pairN = abs(gradientN) >= abs(gradientS);
  let gradient = max(abs(gradientN), abs(gradientS));
  if (pairN) { lengthSign = -lengthSign; }
  let subpixC = clamp(abs(subpixB) * subpixRcpRange, 0.0, 1.0);
  var posB = posM;
  var offNP: vec2<f32>;
  offNP.x = select(rcp.x, 0.0, !horzSpan);
  offNP.y = select(rcp.y, 0.0, horzSpan);
  if (!horzSpan) { posB.x += lengthSign * 0.5; }
  if (horzSpan) { posB.y += lengthSign * 0.5; }
  var posN = posB - offNP * QP[0];
  var posP = posB + offNP * QP[0];
  let subpixD = ((-2.0) * subpixC) + 3.0;
  var lumaEndN = FxaaLuma(FxaaTexTop(posN));
  let subpixE = subpixC * subpixC;
  var lumaEndP = FxaaLuma(FxaaTexTop(posP));
  if (!pairN) { lumaNN = lumaSS; }
  let gradientScaled = gradient * 1.0 / 4.0;
  let lumaMM = lumaM - lumaNN * 0.5;
  let subpixF = subpixD * subpixE;
  let lumaMLTZero = lumaMM < 0.0;
  lumaEndN -= lumaNN * 0.5;
  lumaEndP -= lumaNN * 0.5;
  var doneN = abs(lumaEndN) >= gradientScaled;
  var doneP = abs(lumaEndP) >= gradientScaled;
  if (!doneN) { posN -= offNP * QP[1]; }
  var doneNP = (!doneN) || (!doneP);
  if (!doneP) { posP += offNP * QP[1]; }
  for (var q = 2; q < 12; q++) {
    if (!doneNP) { break; }
    if (!doneN) { lumaEndN = FxaaLuma(FxaaTexTop(posN)) - lumaNN * 0.5; }
    if (!doneP) { lumaEndP = FxaaLuma(FxaaTexTop(posP)) - lumaNN * 0.5; }
    doneN = abs(lumaEndN) >= gradientScaled;
    doneP = abs(lumaEndP) >= gradientScaled;
    if (!doneN) { posN -= offNP * QP[q]; }
    doneNP = (!doneN) || (!doneP);
    if (!doneP) { posP += offNP * QP[q]; }
  }
  var dstN = posM.x - posN.x;
  var dstP = posP.x - posM.x;
  if (!horzSpan) { dstN = posM.y - posN.y; dstP = posP.y - posM.y; }
  let goodSpanN = (lumaEndN < 0.0) != lumaMLTZero;
  let spanLength = (dstP + dstN);
  let goodSpanP = (lumaEndP < 0.0) != lumaMLTZero;
  let spanLengthRcp = 1.0 / spanLength;
  let directionN = dstN < dstP;
  let dst = min(dstN, dstP);
  let goodSpan = select(goodSpanP, goodSpanN, directionN);
  let subpixG = subpixF * subpixF;
  let pixelOffset = (dst * (-spanLengthRcp)) + 0.5;
  let subpixH = subpixG * fxaaQualitySubpix;
  let pixelOffsetGood = select(0.0, pixelOffset, goodSpan);
  let pixelOffsetSubpix = max(pixelOffsetGood, subpixH);
  if (!horzSpan) { posM.x += pixelOffsetSubpix * lengthSign; }
  if (horzSpan) { posM.y += pixelOffsetSubpix * lengthSign; }
  return vec4<f32>(FxaaTexTop(posM).xyz, 1.0);
}

struct Camera {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    eye_time: vec4<f32>,
    direction_day: vec4<f32>,
    settings: vec4<f32>,
    fog: vec4<f32>,
    night_fog: vec4<f32>,
    day_fog: vec4<f32>,
    night_tint: vec4<f32>,
    day_tint: vec4<f32>,
    display: vec4<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var normal_buffer: texture_2d<f32>;
@group(0) @binding(3) var material_buffer: texture_2d<f32>;
@group(0) @binding(4) var noise_volume: texture_3d<f32>;
@group(0) @binding(5) var repeat_sampler: sampler;

struct Light {
    @location(0) position: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) attenuation: vec4<f32>,
    @location(3) sprite: vec4<f32>,
    @location(4) axis: vec4<f32>,
    @location(5) cone: vec4<f32>,
    @location(6) volume: vec4<f32>,
    @location(7) noise_scale: vec4<f32>,
    @location(8) noise_speed: vec4<f32>,
};
struct Sprite {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) position: vec4<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
    @location(2) @interpolate(flat) attenuation: vec4<f32>,
    @location(3) @interpolate(flat) sprite: vec4<f32>,
    @location(4) @interpolate(flat) axis: vec4<f32>,
    @location(5) @interpolate(flat) cone: vec4<f32>,
    @location(6) @interpolate(flat) volume: vec4<f32>,
    @location(7) @interpolate(flat) noise_scale: vec4<f32>,
    @location(8) @interpolate(flat) noise_speed: vec4<f32>,
    @location(9) uv: vec2<f32>,
};

@vertex
fn light_vs(v: Light, @builtin(vertex_index) i: u32) -> Sprite {
    let p = array(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0),
        vec2(-1.0, 1.0), vec2(1.0, -1.0), vec2(1.0, 1.0))[i];
    let size = vec2(camera.settings.x, camera.display.y);
    let lamp_clip = camera.view_proj * vec4(v.position.xyz, 1.0);
    let dir = camera.direction_day.xyz;
    let right = normalize(cross(dir, vec3(0.0, 1.0, 0.0)));
    let up = cross(right, dir);
    let sprite = v.position.w == 0.0;
    let radius = select(v.position.w, v.volume.x, sprite);
    let world = v.position.xyz + radius * (right * p.x + up * p.y);
    var clip = camera.view_proj * vec4(world, 1.0);
    var volume = v.volume;
    if !sprite && v.axis.w == 0.0 {
        let right_clip = camera.view_proj * vec4(v.position.xyz + radius * right, 1.0);
        let radius_px = length((right_clip.xy / right_clip.w - lamp_clip.xy / lamp_clip.w) * size * 0.5);
        volume.w = clamp(radius_px * 0.5, 0.0, 1.0);
        if radius_px < 2.0 {
            clip = vec4(lamp_clip.xy + p * 4.0 * lamp_clip.w / size, lamp_clip.zw);
        }
    }
    if v.axis.w > 0.0 {
        // Enclose the cone with its world-space bounds. The ray test clips the
        // rectangle to the cone and accounts for geometry in front of the beam.
        let cap = v.position.xyz + v.axis.xyz * v.axis.w;
        let r = v.volume.z * v.axis.w;
        let tip = min(v.position.xyz, cap - vec3(r));
        let end = max(v.position.xyz, cap + vec3(r));
        var low = vec2(1.0);
        var high = vec2(-1.0);
        var in_front = false;
        var behind = false;
        for (var corner = 0u; corner < 8u; corner += 1u) {
            let pick = vec3((corner & 1u) != 0u, (corner & 2u) != 0u, (corner & 4u) != 0u);
            let b = camera.view_proj * vec4(select(tip, end, pick), 1.0);
            if b.w > 0.01 {
                in_front = true;
                let ndc = b.xy / b.w;
                low = min(low, ndc);
                high = max(high, ndc);
            } else {
                behind = true;
            }
        }
        if !in_front {
            clip = vec4(2.0, 2.0, 0.5, 1.0);
        } else if behind {
            clip = vec4(p, 0.5, 1.0);
        } else {
            clip = vec4(mix(low, high, p * 0.5 + 0.5), 0.5, 1.0);
        }
    }
    return Sprite(clip, v.position, v.color, v.attenuation, v.sprite,
        v.axis, v.cone, volume, v.noise_scale, v.noise_speed, p * 0.5);
}

fn world_at(pixel: vec2<f32>, d: f32, size: vec2<f32>) -> vec3<f32> {
    let ndc = pixel / size * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let h = camera.inverse_view_proj * vec4(ndc, d, 1.0);
    return h.xyz / h.w;
}

fn distance_attenuation(distance: f32, size: f32, style: vec4<f32>) -> f32 {
    return style.w + style.y * pow(max(0.0, distance - style.w) / size, style.x);
}

fn spotlight_volume(v: Sprite, ray: vec3<f32>, scene_distance: f32) -> vec3<f32> {
    if v.cone.w <= 0.0 { return vec3(0.0); }
    let offset = camera.eye_time.xyz - v.position.xyz;
    let along_ray = dot(v.axis.xyz, ray);
    let along_origin = dot(v.axis.xyz, offset);
    let cos_sq = v.cone.x * v.cone.x;
    let a = along_ray * along_ray - cos_sq;
    let b = along_ray * along_origin - cos_sq * dot(ray, offset);
    let c = along_origin * along_origin - cos_sq * dot(offset, offset);
    let delta = b * b - a * c;
    if delta <= 0.0 || abs(a) < 0.00001 { return vec3(0.0); }

    var t1 = (-b + sqrt(delta)) / a;
    var t2 = (-b - sqrt(delta)) / a;
    var len1 = along_origin + t1 * along_ray;
    let len2 = along_origin + t2 * along_ray;
    if max(len1, len2) <= 0.0 { return vec3(0.0); }

    let cap = (v.position.w - along_origin) / along_ray;
    if len1 > v.position.w || (len1 < 0.0 && len2 > 0.0) {
        t1 = cap;
        len1 = v.position.w;
    }
    if len2 > v.position.w || (len2 < 0.0 && len1 > 0.0) { t2 = cap; }
    t1 = clamp(t1, 0.0, scene_distance);
    t2 = clamp(t2, 0.0, scene_distance);
    let chord = abs(t2 - t1);
    if chord == 0.0 { return vec3(0.0); }

    let taps = max(1u, u32(min(chord / v.noise_speed.w, v.volume.y)));
    var noise = 0.0;
    for (var i = 0u; i < taps; i += 1u) {
        let fraction = f32(i) / f32(max(taps - 1u, 1u));
        let pt = camera.eye_time.xyz + mix(t1, t2, fraction) * ray;
        let tex = pt * vec3(1.0, 3.0, 1.0) * v.noise_scale.xyz
            + camera.eye_time.w * v.noise_speed.xyz;
        noise += textureSampleLevel(noise_volume, repeat_sampler, tex, 0.0).r;
    }
    let noise_gain = pow(noise / f32(taps), v.noise_scale.w);
    let att1 = distance_attenuation(length(offset + ray * t1), v.position.w, v.sprite);
    let att2 = distance_attenuation(length(offset + ray * t2), v.position.w, v.sprite);
    let beam = chord * noise_gain / max(0.001, len1 * (att1 + att2) * 0.5);
    let fog_depth = dot(ray * min(t1, t2), camera.direction_day.xyz);
    let haze = clamp(pow(max(0.0, fog_depth - 50.0) / camera.fog.x, camera.fog.y), 0.0, 1.0);
    return v.color.rgb * min(pow(beam * v.cone.w, v.volume.x), v.sprite.z) * (1.0 - haze);
}

fn spotlight_surface(v: Sprite, world: vec3<f32>, normal: vec3<f32>, surface: vec4<f32>) -> vec3<f32> {
    let delta = v.position.xyz - world;
    let distance = length(delta);
    let light = delta / max(0.0001, distance);
    let height = dot(-delta, v.axis.xyz);
    if height < 0.0 || height > v.axis.w { return vec3(0.0); }
    let rho = dot(-light, v.axis.xyz);
    let cone = pow(clamp((rho - v.cone.x) / max(0.00001, v.cone.y - v.cone.x), 0.0, 1.0), v.cone.z);
    let atten = cone * max(0.0, dot(light, normal)) / distance_attenuation(distance, v.position.w, v.attenuation);
    if atten < 1.0 / v.attenuation.z { return vec3(0.0); }
    let view = normalize(camera.eye_time.xyz - world);
    let exponent = clamp(surface.a, 0.0, 1.0);
    let diffuse = v.color.rgb * surface.rgb * atten * mix(exponent, 1.0, 0.15);
    let spec_color = mix(v.color.rgb, surface.rgb, 0.75) * 4.0;
    let specular = spec_color * atten * pow(max(0.0, dot(reflect(light, normal), view)), 20.0) * exponent;
    return diffuse + specular;
}

struct LocalLight {
    @location(0) surface: vec4<f32>,
    @location(1) overlay: vec4<f32>,
};

@fragment
fn sprite_fs(v: Sprite) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(depth));
    let half_width = f32((size.x + 1) / 2);
    if camera.settings.y == 2.0 || (camera.settings.y == 1.0 && v.clip.x > half_width * 0.5) {
        discard;
    }
    let projected = camera.view_proj * vec4(v.position.xyz, 1.0);
    let base = vec2<i32>(v.clip.xy) * 2;
    var cover = 0.0;
    for (var i = 0u; i < 4u; i += 1u) {
        let q = min(base + vec2(i32(i & 1u), i32(i >> 1u)), size - vec2(1));
        let z = textureLoad(depth, q, 0);
        let eye_z = 10000.0 / (10000.0 - z * 9999.0);
        cover += clamp((eye_z - projected.w) * v.volume.z, 0.0, 1.0);
    }
    let dot_shape = pow(max(0.0, 1.0 - length(v.uv)), v.volume.y);
    let strength = v.sprite.x * (v.sprite.z + dot_shape) * cover * 0.25;
    if strength < 1.0 / v.sprite.w { discard; }
    return vec4(v.color.rgb * strength, 0.0);
}

@fragment
fn light_fs(v: Sprite) -> LocalLight {
    if camera.settings.y == 2.0 || (camera.settings.y == 1.0 && v.clip.x > camera.settings.x * 0.5) {
        discard;
    }
    let size = vec2<f32>(textureDimensions(depth));
    let pixel = vec2<i32>(v.clip.xy);
    let scene_depth = textureLoad(depth, pixel, 0);
    let world = world_at(v.clip.xy, scene_depth, size);
    let packed = textureLoad(normal_buffer, pixel, 0);
    let hit_geometry = packed.w >= 1.0 && packed.w < 33.0;
    let normal = normalize(packed.xyz);
    let surface = textureLoad(material_buffer, pixel, 0);
    if v.axis.w > 0.0 {
        let ray = normalize(world_at(v.clip.xy, 0.5, size) - camera.eye_time.xyz);
        let scene_distance = select(10000.0, distance(world, camera.eye_time.xyz), hit_geometry);
        let volume = spotlight_volume(v, ray, scene_distance);
        var surface_light = vec3(0.0);
        if hit_geometry { surface_light = spotlight_surface(v, world, normal, surface); }
        return LocalLight(vec4(surface_light, 0.0), vec4(volume, 0.0));
    }
    let lamp = v.position.xyz;
    let projected = camera.view_proj * vec4(lamp, 1.0);
    let center = (projected.xy / projected.w * vec2(0.5, -0.5) + vec2(0.5)) * size;
    let screen_dist = length((v.clip.xy - center) / size * vec2(1.778, 1.0) * size.y);
    if !hit_geometry { discard; }
    let camera_to_light = lamp - camera.eye_time.xyz;
    let camera_to_surface = world - camera.eye_time.xyz;
    let ray = normalize(camera_to_surface);
    let center_t = dot(ray, camera_to_light);
    let radius = v.position.w / max(v.volume.w, 0.0001);
    let discriminant = radius * radius - dot(camera_to_light, camera_to_light) + center_t * center_t;
    if discriminant <= 0.0 { discard; }
    let back_depth = dot(ray * (center_t + sqrt(discriminant)), camera.direction_day.xyz);
    let surface_depth = dot(camera_to_surface, camera.direction_day.xyz);
    if surface_depth < back_depth - v.position.w * 2.0 { discard; }
    let diff = lamp - world;
    let distance = length(diff);
    let l = diff / max(0.0001, distance);
    let falloff = v.attenuation;
    let atten = max(0.0, dot(l, normal))
        / max(0.001, falloff.w + falloff.y * pow(distance / v.color.w, falloff.x));
    let fade = v.volume.w;
    let fuzzy = pow(max(0.0, 1.0 - screen_dist / 5.0), 4.0) * fade;
    if atten < 1.0 / falloff.z && fuzzy < 1.0 / falloff.z { discard; }
    let spec_power = clamp(surface.a, 0.0, 1.0);
    let albedo = surface.rgb;
    let view = normalize(camera.eye_time.xyz - world);
    let spec_color = mix(v.color.rgb, albedo, 0.75) * 4.0;
    let spec = spec_color * atten * pow(max(0.0, dot(reflect(l, normal), view)), 20.0) * spec_power;
    let diffuse = v.color.rgb * albedo * atten * mix(spec_power, 1.0, 0.15);
    let fuzzy_color = v.color.rgb * albedo * fuzzy;
    return LocalLight(vec4(mix(fuzzy_color * 0.3, diffuse, fade * 0.8) + mix(fuzzy_color, spec, fade), 0.0), vec4(0.0));
}

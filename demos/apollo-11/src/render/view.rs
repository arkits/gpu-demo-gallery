//! Camera and the View / Primitive uniform buffers (UE 4.2 conventions).
//!
//! Matrices are built as glam column-vector matrices; their memory is exactly
//! UE's row-vector `FMatrix` layout, which is what the D3D shaders read.
//! UE space: left-handed, X forward, Y right, Z up. View space: X right,
//! Y up, Z forward. Projection: reversed Z with an infinite far plane
//! (`FReversedZPerspectiveMatrix(HalfFOV, W, H, Near, Near)`).

use glam::{Mat4, Vec3, Vec4};

use super::ublayout::{self, offset};

pub struct Ub {
    pub data: Vec<u8>,
    table: &'static [(&'static str, u32)],
}

impl Ub {
    pub fn new(table: &'static [(&'static str, u32)], size: usize) -> Ub {
        Ub {
            data: vec![0; size],
            table,
        }
    }
    pub fn f(&mut self, name: &str, v: &[f32]) {
        let o = offset(self.table, name);
        self.data[o..o + v.len() * 4].copy_from_slice(bytemuck::cast_slice(v));
    }
    pub fn i(&mut self, name: &str, v: i32) {
        let o = offset(self.table, name);
        self.data[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    pub fn m(&mut self, name: &str, m: &Mat4) {
        self.f(name, &m.to_cols_array());
    }
    pub fn v3(&mut self, name: &str, v: Vec3) {
        self.f(name, &v.to_array());
    }
    pub fn v4(&mut self, name: &str, v: Vec4) {
        self.f(name, &v.to_array());
    }
}

/// UE `A * B` (apply A, then B) in glam column form.
pub fn ue_mul(a: Mat4, b: Mat4) -> Mat4 {
    b * a
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub location: Vec3,
    pub rotation: glam::Quat,
    /// horizontal FOV in degrees
    pub fov: f32,
    pub aspect: f32,
    pub near: f32,
}

impl Camera {
    /// World -> view (rotation only, about the view origin).
    pub fn view_rotation(&self) -> Mat4 {
        // FInverseRotationMatrix(Rot) * axis swap.
        let r = Mat4::from_quat(self.rotation);
        let inv = r.transpose();
        // axis swap as a column-vector matrix: view.x = world.y, view.y = world.z, view.z = world.x
        let swap = Mat4::from_cols(
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(1.0, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 1.0, 0.0, 0.0),
            Vec4::W,
        );
        swap * inv
    }

    /// Reversed-Z infinite perspective, UE row-vector form transposed to glam.
    pub fn projection(&self, width: f32, height: f32) -> Mat4 {
        let half = (self.fov.to_radians() * 0.5).tan();
        // FReversedZPerspectiveMatrix(HalfFOV, Width, Height, MinZ, MaxZ=MinZ):
        //  [1/tan, 0, 0, 0; 0, W/tan/H, 0, 0; 0, 0, 0, 1; 0, 0, MinZ, 0]
        let (sx, sy) = (1.0 / half, width / half / height);
        Mat4::from_cols(
            Vec4::new(sx, 0.0, 0.0, 0.0),
            Vec4::new(0.0, sy, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 0.0, 1.0),
            Vec4::new(0.0, 0.0, self.near, 0.0),
        )
    }
}

/// Values the View uniform buffer needs beyond the camera.
pub struct ViewParams {
    pub width: u32,
    pub height: u32,
    /// Size of the scene render targets (view rect may be smaller).
    pub buffer_width: u32,
    pub buffer_height: u32,
    pub exposure_scale: f32,
    pub game_time: f32,
    pub real_time: f32,
    pub frame: u32,
    pub sun_direction: Vec3,
    pub sun_color: Vec4,
    pub temporal_jitter: [f32; 2],
}

pub struct ViewMatrices {
    pub view: Mat4,
    pub proj: Mat4,
    pub translated_world_to_view: Mat4,
    pub translated_world_to_clip: Mat4,
    pub world_to_clip: Mat4,
    pub pre_view_translation: Vec3,
    pub view_origin: Vec3,
}

pub fn matrices(cam: &Camera, p: &ViewParams) -> ViewMatrices {
    let rot = cam.view_rotation();
    let mut proj = cam.projection(p.width as f32, p.height as f32);
    // Temporal AA sub-pixel jitter: FMatrix projection [2][0],[2][1] += offsets.
    proj.z_axis.x += p.temporal_jitter[0];
    proj.z_axis.y += p.temporal_jitter[1];
    let pre = -cam.location;
    let view = rot * Mat4::from_translation(pre);
    let tw2v = rot;
    ViewMatrices {
        view,
        proj,
        translated_world_to_view: tw2v,
        translated_world_to_clip: proj * tw2v,
        world_to_clip: proj * view,
        pre_view_translation: pre,
        view_origin: cam.location,
    }
}

/// FViewUniformShaderParameters for one view (FViewInfo::CreateUniformBuffer).
pub fn view_uniforms(
    cam: &Camera,
    p: &ViewParams,
    prev: Option<&ViewMatrices>,
) -> (Vec<u8>, ViewMatrices) {
    let m = matrices(cam, p);
    let mut u = Ub::new(ublayout::VIEW, ublayout::VIEW_SIZE);
    let _inv_proj = m.proj.inverse();
    let view_to_tw = m.translated_world_to_view.inverse();
    u.m("TranslatedWorldToClip", &m.translated_world_to_clip);
    u.m("WorldToClip", &m.world_to_clip);
    u.m("TranslatedWorldToView", &m.translated_world_to_view);
    u.m("ViewToTranslatedWorld", &view_to_tw);
    u.m("ViewToClip", &m.proj);
    u.m(
        "ClipToTranslatedWorld",
        &m.translated_world_to_clip.inverse(),
    );
    // ScreenToWorld = FMatrix(1,0,0,0 / 0,1,0,0 / 0,0,ProjM[2][2],1 / 0,0,ProjM[3][2],0) * InvViewProj
    let screen = Mat4::from_cols(
        Vec4::new(1.0, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 1.0, 0.0, 0.0),
        Vec4::new(0.0, 0.0, m.proj.z_axis.z, 1.0),
        Vec4::new(0.0, 0.0, m.proj.w_axis.z, 0.0),
    );
    u.m("ScreenToWorld", &(m.world_to_clip.inverse() * screen));
    u.m(
        "ScreenToTranslatedWorld",
        &(m.translated_world_to_clip.inverse() * screen),
    );
    let r = view_to_tw;
    u.v3("ViewForward", r.z_axis.truncate());
    u.v3("ViewUp", r.y_axis.truncate());
    u.v3("ViewRight", r.x_axis.truncate());
    // InvDeviceZToWorldZTransform (CreateInvDeviceZToWorldZTransform) for reversed infinite Z:
    // DepthMul = ProjM[2][2] = 0, DepthAdd = ProjM[3][2] = Near.
    let (depth_mul, depth_add) = (m.proj.z_axis.z, m.proj.w_axis.z);
    let (subtract, multiply) = if depth_add.abs() > 0.0 {
        (depth_mul / depth_add, 1.0 / depth_add)
    } else {
        (0.0, 0.0)
    };
    u.f(
        "InvDeviceZToWorldZTransform",
        &[0.0, 0.0, multiply, subtract],
    );
    // ScreenPositionScaleBias: maps clip xy/w to buffer UV.
    let (bw, bh) = (p.buffer_width as f32, p.buffer_height as f32);
    let (vw, vh) = (p.width as f32, p.height as f32);
    u.f(
        "ScreenPositionScaleBias",
        &[
            vw / bw / 2.0,
            -vh / bh / 2.0,
            (vh / 2.0) / bh,
            (vw / 2.0) / bw,
        ],
    );
    u.f("ScreenTexelBias", &[0.0, 0.0, 0.0, 0.0]);
    u.f("ViewSizeAndSceneTexelSize", &[vw, vh, 1.0 / bw, 1.0 / bh]);
    u.f(
        "ViewOrigin",
        &[m.view_origin.x, m.view_origin.y, m.view_origin.z, 0.0],
    );
    u.f("TranslatedViewOrigin", &[0.0, 0.0, 0.0, 0.0]);
    u.f(
        "ExposureScale",
        &[p.exposure_scale, p.exposure_scale, p.exposure_scale, 1.0],
    );
    // Override parameters: no debug view mode (diffuse/specular from material, normal untouched).
    u.f("DiffuseOverrideParameter", &[0.0, 0.0, 0.0, 1.0]);
    u.f("SpecularOverrideParameter", &[0.0, 0.0, 0.0, 1.0]);
    u.f("NormalOverrideParameter", &[0.0, 0.0, 0.0, 1.0]);
    u.f("RoughnessOverrideParameter", &[0.0, 1.0]);
    u.v3("PreViewTranslation", m.pre_view_translation);
    u.f("OutOfBoundsMask", &[0.0]);
    u.v3("ViewOriginDelta", Vec3::ZERO);
    u.f("CullingSign", &[1.0]);
    u.f("NearPlane", &[cam.near]);
    u.f(
        "AdaptiveTessellationFactor",
        &[0.5 * p.height as f32 / (cam.fov.to_radians() * 0.5).tan()],
    );
    u.f("GameTime", &[p.game_time]);
    u.f("RealTime", &[p.real_time]);
    u.i("Random", 0);
    u.i("FrameNumber", p.frame as i32);
    u.f("UseLightmaps", &[0.0]);
    u.f("UnlitViewmodeMask", &[0.0]);
    u.f("ReflectionLightmapMixingMask", &[0.0]);
    u.v4("DirectionalLightColor", p.sun_color);
    u.v3("DirectionalLightDirection", p.sun_direction);
    u.f("UpperSkyColor", &[0.0; 4]);
    u.f("LowerSkyColor", &[0.0; 4]);
    u.f("TemporalAAParams", &[0.0, 1.0, 0.0, 0.0]);
    u.f("GeneralPurposeTweak", &[1.0]);
    u.f("DemosaicVposOffset", &[0.0]);
    let pm = prev.unwrap_or(&m);
    u.m("PrevProjection", &pm.proj);
    u.m("PrevViewProj", &pm.world_to_clip);
    u.m(
        "PrevViewRotationProj",
        &(pm.proj * pm.translated_world_to_view),
    );
    u.m("PrevTranslatedWorldToClip", &pm.translated_world_to_clip);
    u.v3("PrevViewOrigin", pm.view_origin);
    u.v3("PrevPreViewTranslation", pm.pre_view_translation);
    u.m("PrevInvViewProj", &pm.world_to_clip.inverse());
    u.m(
        "PrevScreenToTranslatedWorld",
        &(pm.translated_world_to_clip.inverse() * screen),
    );
    u.f("IndirectLightingColorScale", &[1.0, 1.0, 1.0]);
    u.f("HdrMosaic", &[0.0]);
    u.f("RenderTargetSize", &[bw, bh]);
    u.f(
        "SceneTextureMinMax",
        &[0.0, 0.0, (vw - 0.5) / bw, (vh - 0.5) / bh],
    );
    u.f("PolarizingFilterWeight", &[0.0]);
    (u.data, m)
}

/// FPrimitiveUniformShaderParameters (GetPrimitiveUniformShaderParameters).
pub fn primitive_uniforms(
    local_to_world: &Mat4,
    bounds_origin: Vec3,
    bounds_extent: Vec3,
    radius: f32,
    local_min: Vec3,
    local_max: Vec3,
    actor: Vec3,
) -> Vec<u8> {
    let mut u = Ub::new(ublayout::PRIMITIVE, ublayout::PRIMITIVE_SIZE);
    u.m("LocalToWorld", local_to_world);
    u.m("WorldToLocal", &local_to_world.inverse());
    u.f(
        "ObjectWorldPositionAndRadius",
        &[bounds_origin.x, bounds_origin.y, bounds_origin.z, radius],
    );
    u.v3("ObjectBounds", bounds_extent);
    u.f(
        "LocalToWorldDeterminantSign",
        &[local_to_world.determinant().signum()],
    );
    u.v3("ActorWorldPosition", actor);
    u.f("DecalReceiverMask", &[1.0]);
    u.f("ObjectOrientation", &[0.0, 0.0, 1.0, 0.0]);
    let sx = local_to_world.x_axis.truncate().length();
    let sy = local_to_world.y_axis.truncate().length();
    let sz = local_to_world.z_axis.truncate().length();
    u.f("NonUniformScale", &[sx, sy, sz, 0.0]);
    u.f("InvNonUniformScale", &[1.0 / sx, 1.0 / sy, 1.0 / sz, 0.0]);
    u.v3("LocalObjectBoundsMin", local_min);
    u.v3("LocalObjectBoundsMax", local_max);
    u.f("LpvBiasMultiplier", &[1.0]);
    u.data
}

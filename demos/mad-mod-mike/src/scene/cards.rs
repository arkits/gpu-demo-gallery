//! Authored motion graphics and the computer turntable.
use super::{
    Error, Gpu, Interlude, Loader, Model, Pipelines, SAMPLES, Shot, Style, demo, texture_group,
};
use glam::{Mat4, Vec3};

pub(super) struct BuildStage {
    camera: Option<usize>,
    transforms: Vec<usize>,
    pub(super) visible: Vec<bool>,
    pub(super) center: Vec3,
}

impl BuildStage {
    pub(super) fn new(world: &Model) -> Self {
        let rest = world.rest();
        let transforms = (0..rest.len())
            .filter(|&i| world.ancestors(Some(i)).any(|n| n == "NewCompRot"))
            .collect();
        let visible: Vec<_> = world
            .shapes
            .iter()
            .map(|shape| {
                world.ancestors(shape.transform).any(|n| n == "NewCompRot")
                    && !world
                        .ancestors(shape.transform)
                        .any(|n| n == "MMB_NewCompCardAsm")
            })
            .collect();
        let case = world.shapes.iter().zip(&visible).find(|(shape, visible)| {
            **visible && shape.primary && shape.name.starts_with("MMB_NewComputer_SHAPE")
        });
        let center = case.map_or(Vec3::new(229.0, 108.0, 91.0), |(shape, _)| {
            world.bones(shape, rest)[0].transform_point3(shape.center)
        });
        Self {
            camera: world.find("mgCam"),
            transforms,
            visible,
            center,
        }
    }

    pub(super) fn pose(&self, world: &Model, t: f32, fov: f32) -> (Vec<Mat4>, Shot) {
        let mut pose = world.rest().to_vec();
        let rotation = Mat4::from_translation(self.center)
            * Mat4::from_rotation_y(-1.35 + std::f32::consts::TAU * 1.38 * t)
            * Mat4::from_translation(-self.center);
        for &i in &self.transforms {
            pose[i] = rotation * pose[i];
        }
        let mut shot = Shot::orbit(self.center, -1.55, -0.14, 112.0, fov);
        if let Some(camera) = self.camera {
            shot.place = pose[camera];
        }
        (pose, shot)
    }
}

const CARD_SHAPES: [&str; 11] = [
    "mg1a", "mg2a", "mg2b", "mg2c", "mg3a", "mg3b", "mg5a", "mg5b", "L3_bkg", "L3_GR", "L3_WS",
];

struct StoryCard {
    group: wgpu::BindGroup,
    placement: [f32; 4],
    half_height: f32,
    opaque: bool,
}

pub(super) struct StoryCards {
    cards: Vec<StoryCard>,
    points: wgpu::Buffer,
    pipeline: wgpu::RenderPipeline,
    backdrop: wgpu::RenderPipeline,
}

impl StoryCards {
    pub(super) fn new(
        gpu: &Gpu,
        loader: &mut Loader<'_>,
        pipelines: &mut Pipelines<'_>,
        sampler: &wgpu::Sampler,
    ) -> Result<Self, Error> {
        let blank = loader.view(None)?;
        let scene = loader.files.scene(demo::CARDS)?;
        let mut cards = Vec::new();
        for name in CARD_SHAPES {
            let name = format!("shape_{name}");
            let shape = scene
                .nodes("shapes")
                .iter()
                .flat_map(|group| group.nodes("children"))
                .find(|shape| shape.name == name)
                .ok_or_else(|| format!("missing card {name}"))?;
            let placement = shape
                .nodes("vertexShaderParams")
                .iter()
                .find(|param| param.text("paramName") == "posData")
                .and_then(|param| param.vec("value"))
                .ok_or_else(|| format!("missing card placement for {name}"))?;
            let texture = shape
                .nodes("fragmentShaderParams")
                .iter()
                .find(|param| param.text("paramName") == "cardTex")
                .and_then(|param| {
                    scene
                        .nodes("textures")
                        .iter()
                        .find(|tex| tex.name == param.text("texture"))
                })
                .ok_or_else(|| format!("missing card texture for {name}"))?;
            let half_height = scene
                .nodes("geometries")
                .iter()
                .find(|geo| geo.name == shape.text("geometry"))
                .and_then(|geo| {
                    geo.nodes("data")
                        .iter()
                        .find(|data| data.text("channelName") == "a2v.objCoord")
                })
                .and_then(|data| data.floats("value").get(1))
                .map(|y| y.abs())
                .ok_or_else(|| format!("missing card geometry for {name}"))?;
            let image = loader.view(Some(texture.text("filename")))?;
            cards.push(StoryCard {
                group: texture_group(
                    &gpu.device,
                    &loader.layout,
                    &[image, blank.clone(), blank.clone(), blank.clone()],
                    sampler,
                    &loader.blank_cube,
                ),
                placement,
                half_height,
                opaque: shape.text("renderSettings") == "card1_noalpha_rs",
            });
        }
        let input = [Some(wgpu::VertexBufferLayout {
            array_stride: 24,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x2],
        })];
        let mut make = |samples| {
            pipelines.make(Style {
                vertex: "vs_story",
                fragment: "fs_story",
                buffers: &input,
                blend: crate::model::Blend::Alpha,
                cull: false,
                depth: None,
                samples,
            })
        };
        Ok(Self {
            cards,
            points: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("motion graphics cards"),
                size: (CARD_SHAPES.len() * 6 * 24) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            pipeline: make(1),
            backdrop: make(SAMPLES),
        })
    }

    pub(super) fn prepare(&self, gpu: &Gpu, card: Interlude, t: f32, aspect: f32) -> Vec<usize> {
        let ramp = |a: f32, b: f32| ((t - a) / (b - a)).clamp(0.0, 1.0);
        let layers = match card {
            Interlude::Help => vec![(0, 1.0, 1.0)],
            Interlude::Montage => vec![
                (1, f32::from(t < 0.4), 2.0 - (3.0 * t).min(1.0).sqrt()),
                (
                    2,
                    ramp(0.30, 0.35) * f32::from(t < 0.8),
                    1.0 + 0.5 * (2.0 * (t - 0.3)).clamp(0.0, 1.0).powi(2),
                ),
                (3, ramp(0.65, 0.70), 1.0),
            ],
            Interlude::Build => vec![(4, 1.0, 1.0), (5, 1.0, 1.0)],
            Interlude::Credits => vec![
                (
                    6,
                    ramp(0.0, 0.02 / 1.04) * (1.0 - ramp(0.38 / 1.04, 0.4 / 1.04)),
                    1.0,
                ),
                (
                    7,
                    ramp(0.42 / 1.04, 0.44 / 1.04) * (1.0 - ramp(0.98 / 1.04, 1.0 / 1.04)),
                    1.0,
                ),
            ],
        };
        self.prepare_layers(gpu, &layers, aspect)
    }

    pub(super) fn lower_third(&self, gpu: &Gpu, take: usize, time: f32, aspect: f32) -> Vec<usize> {
        let (title, start, stop) = match take {
            0 => (9, 5.3, 8.3),
            4 => (10, 0.55, 5.5),
            _ => return Vec::new(),
        };
        let alpha =
            ((time - start) / 0.35).clamp(0.0, 1.0) * ((stop - time) / 0.55).clamp(0.0, 1.0);
        self.prepare_layers(gpu, &[(8, alpha, 1.0), (title, alpha, 1.0)], aspect)
    }

    fn prepare_layers(&self, gpu: &Gpu, layers: &[(usize, f32, f32)], aspect: f32) -> Vec<usize> {
        let mut indices = Vec::new();
        for &(layer, alpha, zoom) in layers {
            if alpha <= 0.0 {
                continue;
            }
            let card = &self.cards[layer];
            let [cx, cy, scale, angle] = card.placement;
            let (sin, cos) = angle.sin_cos();
            let scale = scale * zoom;
            let quad = [
                (-1.0, -1.0),
                (1.0, -1.0),
                (-1.0, 1.0),
                (-1.0, 1.0),
                (1.0, -1.0),
                (1.0, 1.0),
            ];
            let vertices = quad.map(|(x, y)| {
                let h = y * card.half_height;
                [
                    cx + (cos * x - sin * h) * scale * aspect.min(1.0),
                    cy + (sin * x + cos * h) * scale * aspect.max(1.0),
                    0.5 + 0.5 * x,
                    0.5 + 0.5 * y,
                    alpha,
                    f32::from(card.opaque),
                ]
            });
            gpu.queue.write_buffer(
                &self.points,
                (layer * 6 * 24) as u64,
                bytemuck::cast_slice(&vertices),
            );
            indices.push(layer);
        }
        indices
    }

    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, layers: &[usize], backdrop: bool) {
        pass.set_pipeline(if backdrop {
            &self.backdrop
        } else {
            &self.pipeline
        });
        pass.set_vertex_buffer(0, self.points.slice(..));
        for &layer in layers {
            pass.set_bind_group(1, &self.cards[layer].group, &[]);
            let start = layer as u32 * 6;
            pass.draw(start..start + 6, 0..1);
        }
    }
}

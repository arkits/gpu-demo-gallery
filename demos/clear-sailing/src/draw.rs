// Drawing a frame: the passes in the order FUN_00424580 queued them (chopiness, shadow,
// reflection, the scene into `sceneColorTex`, then FUN_00421ea0's blur and composite)
// and the menus over everything.

const BLEND: (wgpu::BlendFactor, wgpu::BlendFactor) = (wgpu::BlendFactor::SrcAlpha, wgpu::BlendFactor::OneMinusSrcAlpha);

impl Demo {
    /// GeometryChannel playback (`FUN_00478800`): keyframes over 0 to 1.5 s, looping.
    fn morph_sails(&mut self, gpu: &Gpu, gl: &mut Gl) {
        let t = self.time as f32;
        for s in &mut self.shapes {
            let Some(m) = &s.sail else { continue };
            let end = *m.times.last().unwrap_or(&1.0);
            if end <= 0.0 {
                continue;
            }
            let k = t.rem_euclid(end);
            let i = m.times.iter().rposition(|&x| x <= k).unwrap_or(0);
            let j = (i + 1).min(m.times.len() - 1);
            let f = if j == i { 0.0 } else { (k - m.times[i]) / (m.times[j] - m.times[i]) };
            let lerp = |a: &[Vec3], b: &[Vec3], norm: bool| -> Vec<Vec3> {
                a.iter().zip(b).map(|(x, y)| {
                    let v = x.lerp(*y, f);
                    if norm { v.normalize_or_zero() } else { v }
                }).collect()
            };
            let pos = lerp(&m.pos[i], &m.pos[j], false);
            let nor = if m.nor[i].is_empty() { m.base.nor.clone() } else { lerp(&m.nor[i], &m.nor[j], true) };
            gl.replace_mesh(gpu, s.mesh, &expand(&m.base, Some((&pos, &nor))));
        }
    }

    fn quad(gl: &mut Gl, program: usize, surface: &Surface, at: Vec2, size: Vec2, flip: bool) {
        let to = |x: f32, y: f32| Vec4::new(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
        let corner = |cx: f32, cy: f32| {
            let v = if flip { 1.0 - cy } else { cy };
            Vertex::new(to(at.x + size.x * cx, at.y + size.y * cy), [1.0; 4]).uv(0, cx, v)
        };
        let v = [corner(0.0, 0.0), corner(1.0, 0.0), corner(1.0, 1.0), corner(0.0, 1.0)];
        let mut state = State::new(program);
        if program == UI {
            state = state.blend(BLEND.0, BLEND.1);
        }
        gl.quad(state, surface, v);
    }

    pub fn draw(&mut self, gpu: &Gpu, gl: &mut Gl, (w, h): (u32, u32)) {
        self.morph_sails(gpu, gl);
        // FUN_00429850: the splinters in flight write their particles to their meshes.
        for (mesh, body, idx) in &self.splinters {
            if body.active {
                gl.replace_mesh(gpu, *mesh, &splinter_vertices(body, idx));
            }
        }
        let aspect = w as f32 / h.max(1) as f32;
        // default_camera: fieldOfView 0.5 (vertical); FUN_00424580 fixes near at 10 and
        // far at 100000.
        let proj = projection(0.5, aspect, 10.0, 100000.0);
        let (view, eye) = match self.light_view {
            true => (self.light.view(), self.light.eye()),
            false => (self.camera.view(), self.camera.eye()),
        };
        let vp = proj * view;
        let ship = self.ship_matrix();
        // spotLightShape1_cam: fieldOfView 0.2, near 4000, far 6000, square.
        let lvp = projection(0.2, 1.0, 4000.0, 6000.0) * self.light.view();
        let shadow_tex = window() * lvp;
        let gl_window = Mat4::from_cols_array_2d(&[[0.5, 0.0, 0.0, 0.0], [0.0, 0.5, 0.0, 0.0], [0.0, 0.0, 0.5, 0.0], [0.5, 0.5, 0.5, 1.0]]) * lvp;
        let light_dir = -Vec3::new(gl_window.z_axis.x, gl_window.z_axis.y, gl_window.z_axis.z).normalize();
        let fog = self.water_fog();
        let fnf = self.fog_near_far();
        self.tris = 0;

        // chopinessPass: the ocean grid seen from the camera, last frame's chop carried on.
        let fwd = (self.camera.target - eye).normalize_or_zero();
        self.ocean.update(eye, fwd, &ocean::frustum(vp));
        let ocean_verts = self.ocean_vertices();
        gl.replace_mesh(gpu, self.ocean_mesh, &ocean_verts);
        let (cur, prev) = (self.chop[(self.frames % 2) as usize], self.chop[((self.frames + 1) % 2) as usize]);
        gl.begin([0.0, 0.0, 0.0, 1.0]);
        gl.to(Some(cur), Some([0.0, 0.0, 0.0, 1.0]));
        let mut s = Surface::textures(&[prev]);
        rows(&mut s, 0, clip(vp));
        rows(&mut s, 4, self.prev_view_proj);
        gl.draw_mesh(State::new(CHOP).vertex("vchop").depth(Depth::LessEqual(true)), &s, self.ocean_mesh);
        self.prev_view_proj = vp;

        // shadowPass: the hull's depth from the light, polygon offset 16, 16.
        gl.to(Some(self.shadow), Some([1.0; 4]));
        for shape in &self.shapes {
            let mut s = Surface::default();
            rows(&mut s, 0, clip(lvp * ship * shape.local));
            s.params[4] = [16.0, 16.0, 0.0, 0.0];
            let state = State::new(WHITE).vertex("vwhite").depth(Depth::Less(true));
            gl.draw_mesh(state, &s, shape.mesh);
        }

        // reflectionPass: the listed shapes from the camera mirrored in the water,
        // alpha 0.5 (g_alphaBias 0.5, 0), lanterns and windows 1.
        let mirror = Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0));
        let rvp = proj * view * mirror;
        gl.to(Some(self.reflection), Some([0.0; 4]));
        for shape in self.shapes.iter().filter(|s| s.reflected) {
            let bias = if shape.program == GLOW { [1.0, 1.0] } else { [0.5, 0.0] };
            self.draw_shape(gl, shape, ship, rvp, shadow_tex, light_dir, eye, bias, true);
        }

        // nvPrimaryRenderPass into sceneColorTex.
        let target = self.scene;
        gl.to(Some(target), Some([0.0; 4]));
        // Background `bg`: _bkg.vp30 / _texcube.fp30.
        let mut s = Surface::default().cube(self.sky_bg);
        rows(&mut s, 0, clip(vp));
        s.params[4] = eye.extend(0.0).to_array();
        s.params[5] = [self.slider("sky_fog_red"), self.slider("sky_fog_green"), self.slider("sky_fog_blue"), self.slider("sky_fog_amount")];
        s.params[6] = [self.slider("sky_fog_height") * 100.0, 0.0, 0.0, 0.0];
        gl.draw_mesh(State::new(SKY).vertex("vsky"), &s, self.cube_mesh);
        // sortSet 0: the ship, then the ocean.
        for shape in &self.shapes {
            let bias = if shape.program == GLOW { [0.0, 1.0] } else { [-3.0, 1.0] };
            self.draw_shape(gl, shape, ship, vp, shadow_tex, light_dir, eye, bias, false);
        }
        let mut s = Surface::textures(&[cur, self.turbulence, self.noise, self.reflection]).cube(self.sky_spec);
        rows(&mut s, 0, clip(vp));
        s.params[4] = eye.extend(0.0).to_array();
        s.params[5] = [0.5, 0.5, 0.5, 0.5];
        s.params[6] = [80.0 + self.ship.pos.z, self.ship.pos.z - 200.0, 0.0, 0.0];
        rows(&mut s, 7, window() * rvp);
        // shipPlane through the ship (FUN_0041a6c0): its normal is the reflection
        // camera's +0x44, the second of the frustum planes it keeps at +0x34 (far).
        let n = ocean::frustum(rvp)[1].truncate();
        s.params[11] = [n.x, n.y, n.z, -n.dot(self.ship.pos)];
        s.params[12] = fog;
        s.params[13] = fnf;
        gl.draw_mesh(State::new(OCEAN).vertex("vocean").depth(Depth::LessEqual(true)), &s, self.ocean_mesh);
        self.tris += (self.ocean.width - 1) * (self.ocean.height - 1) * 2;
        // The splinters, their vertices where their particles are (FUN_00429370).
        for (mesh, _, _) in &self.splinters {
            let mut s = Surface::default();
            rows(&mut s, 0, clip(vp));
            gl.draw_mesh(State::new(SPLINTERS).vertex("vwhite").depth(Depth::LessEqual(true)), &s, *mesh);
        }
        // sortSet 1: ropes, spray and splashes.
        let mut s = Surface::default();
        rows(&mut s, 0, clip(vp * ship));
        rows(&mut s, 4, view * ship);
        s.params[8] = [self.slider("ropeColor"), 0.0, 0.0, 0.0];
        let rope = State::new(ROPE).vertex("vrope").lines().blend(BLEND.0, BLEND.1).depth(Depth::LessEqual(true));
        gl.draw_mesh(rope, &s, self.ropes);
        let _ = self.rope_count;
        let sprite = |gl: &mut Gl, program: usize, vertex: &'static str, tex: usize, items: &[crate::particles::Particle], extra: [f32; 4], sort: bool| {
            if items.is_empty() {
                return;
            }
            let mut order: Vec<(f32, Vertex)> = items
                .iter()
                .map(|p| ((view * p.pos.extend(1.0)).z, Vertex::new(p.pos.extend(p.age), [0.0; 4])))
                .collect();
            if sort {
                order.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            let inst: Vec<Vertex> = order.into_iter().map(|(_, v)| v).collect();
            let mut s = Surface::textures(&[tex]);
            rows(&mut s, 0, clip(vp));
            rows(&mut s, 4, view);
            s.params[8] = extra;
            s.params[9] = [1024.0, 512.0, 0.0, 0.0];
            let state = State::new(program).vertex(vertex).blend(BLEND.0, BLEND.1).depth(Depth::LessEqual(false));
            gl.draw_instances(state, &s, self.quad, &inst);
        };
        sprite(gl, SPRAY, "vspray", self.froth, &self.spray.items, [0.0; 4], true);
        sprite(gl, SPRAY, "vspray", self.froth, &self.splash.items, [0.0; 4], true);
        // sortSet 2: smoke and debris (smoke_v, smoke_f).
        let smoke = [self.slider("smoke_size_slider") * 100000.0, self.slider("smoke_grow_slider") * 100000.0, self.slider("smoke_age_slider") * 100.0, 0.0];
        sprite(gl, SMOKE, "vsmoke", self.smoke_atlas, &self.smoke.items, smoke, true);
        sprite(gl, SMOKE, "vsmoke", self.smoke_atlas, &self.debris.items, smoke, true);

        // FUN_00421ea0's chain to the window.
        let dims = |(w, h): (u32, u32)| [w as f32, h as f32, 1.0 / w as f32, 1.0 / h as f32];
        let full = |gl: &mut Gl, program: usize, s: &Surface| Self::quad(gl, program, s, Vec2::ZERO, Vec2::ONE, false);
        if self.hdr {
            gl.to(Some(self.blurx), None);
            full(gl, BLURX, &Surface::textures(&[self.scene]).param(0, dims((self.scene_size.0 / 2, self.scene_size.1 / 2))));
            gl.to(Some(self.blury), None);
            full(gl, BLURY, &Surface::textures(&[self.blurx]).param(0, dims((self.scene_size.0 / 4, self.scene_size.1 / 4))));
            gl.to(None, None);
            full(gl, COMP, &Surface::textures(&[self.blury, self.scene]).param(0, dims((w, h))));
        } else {
            gl.to(None, None);
            full(gl, COPY, &Surface::textures(&[gl::WHITE, self.scene]).param(0, dims((w, h))));
        }

        // main_menu: pictures stored upside down, as the viewer uploads them.
        if self.menus {
            for (k, icon) in self.icons.iter().enumerate() {
                let quit = k == self.icons.len() - 1;
                if quit && !self.actions_open {
                    continue;
                }
                let s = Surface::textures(&[icon.texture]).param(0, [1.0; 4]);
                Self::quad(gl, UI, &s, icon.at, icon.size, true);
            }
            if self.about {
                let s = Surface::textures(&[self.about_box.texture]).param(0, [1.0; 4]);
                Self::quad(gl, UI, &s, self.about_box.at, self.about_box.size, true);
            }
        }
        let _ = self.refl_size;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_shape(&self, gl: &mut Gl, shape: &Shape, ship: Mat4, vp: Mat4, shadow_tex: Mat4, light_dir: Vec3, eye: Vec3, bias: [f32; 2], mirrored: bool) {
        let model = ship * shape.local;
        let mut s = Surface::textures(&[shape.color, shape.bump, shape.ambient, self.shadow]).cube(self.sky_diffuse).cube2(self.sky_spec);
        rows(&mut s, 0, model);
        rows(&mut s, 4, clip(vp));
        rows(&mut s, 8, shadow_tex);
        let obj_eye = model.inverse().transform_point3(eye);
        s.params[12] = obj_eye.extend(0.0).to_array();
        s.params[13] = self.water_fog();
        s.params[14] = self.fog_near_far();
        s.params[15] = self.lighting(shape.program == SAIL);
        s.params[16] = [bias[0], bias[1], 0.0, 0.0];
        s.params[17] = light_dir.extend(0.0).to_array();
        let mut state = State::new(shape.program).vertex("vship").depth(Depth::LessEqual(true));
        if !shape.two_sided {
            state = state.cull(if mirrored { wgpu::Face::Front } else { wgpu::Face::Back });
        }
        gl.draw_mesh(state, &s, shape.mesh);
    }

    /// The grid's vertices: position, rest position, normal, chop.
    fn ocean_vertices(&self) -> Vec<Vertex> {
        self.ocean
            .points
            .iter()
            .map(|p| {
                Vertex::new(p.pos.extend(1.0), [p.base[0], p.base[1], 0.0, 0.0])
                    .uvw(0, p.normal.extend(0.0).to_array())
                    .uvw(1, [p.chop, 0.0, 0.0, 0.0])
            })
            .collect()
    }
}

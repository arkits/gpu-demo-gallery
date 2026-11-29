//! Values taken by running HumanHead.exe's own code under Unicorn (see docs/ENGINE.md).
use human_head::image::{Image, Texels, cross};
use human_head::scene::Scene;

fn waxy(w: f32) -> ([f32; 4], [f32; 4]) {
    // A scene with only the skin shader's two parameters.
    let text = r#"Scene { shaders [ Shader threeLayerSkin_f { filename "x" profile ps_4_0 entryFunc "main"
        shaderParams [ ConstantBuffer { paramName "s_shaderParams" constants [
            FloatParam { paramName "s_nonBlur" value 0 0 0 0 } FloatParam { paramName "s_blur32" value 0 0 0 0 } ] } ] } ] }"#;
    let n = nv_scene::nma::read(text).unwrap();
    let empty = nv_scene::nma::read("Scene { }").unwrap();
    let mut s = Scene::build(&n, &empty, &n).unwrap();
    human_head::demo::waxy(&mut s, w);
    (*s.float_param_mut("threeLayerSkin_f", "s_nonBlur").unwrap(), *s.float_param_mut("threeLayerSkin_f", "s_blur32").unwrap())
}

#[test]
fn waxy_matches_0x40cd20() {
    let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
    assert!(close(waxy(0.0).0, [5.0, 5.0, 5.0, 0.0]));
    assert!(close(waxy(0.25).0, [2.8255115, 2.8805294, 2.8306694, 0.0]));
    assert!(close(waxy(0.25).1, [0.220194, 0.0, 0.0, 0.0]));
    assert!(close(waxy(0.5).0, [0.651023, 0.761059, 0.661339, 0.0]));
    assert!(close(waxy(0.75).1, [2.610097, 2.5, 2.5, 0.0]));
    assert!(close(waxy(1.0).1, [5.0, 5.0, 5.0, 0.0]));
}

#[test]
fn cross_matches_0x4a5e70() {
    // A 3 × 4 cross of 4-texel faces whose texels hold their (x, y) as viewed (row 0 at the
    // top); the loader keeps rows bottom first, so store them so.
    let f = 4;
    let (w, h) = (3 * f, 4 * f);
    let mut data = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let o = ((h - 1 - y) * w + x) * 4;
            data[o..o + 4].copy_from_slice(&[x as u8, y as u8, 0, 255]);
        }
    }
    let img = Image { width: w as u32, height: h as u32, texels: Texels::Rgba8, data, alpha: false };
    let faces = cross(img).unwrap();
    let at = |i: usize, c: usize, r: usize| {
        let d = &faces[i].data[(r * f + c) * 4..];
        (d[0] as usize, d[1] as usize)
    };
    // The decoded image M is the view mirrored left to right: M(x, y) = view(W-1-x, y).
    let m = |x: usize, y: usize| (w - 1 - x, y);
    // Run of the original on a coded M (first and last rows of each face).
    assert_eq!(at(0, 0, 0), m(0, 4));
    assert_eq!(at(0, 3, 3), m(3, 7));
    assert_eq!(at(1, 0, 0), m(7, 3));
    assert_eq!(at(1, 3, 3), m(4, 0));
    assert_eq!(at(2, 0, 0), m(7, 15));
    assert_eq!(at(2, 3, 3), m(4, 12));
    assert_eq!(at(3, 0, 0), m(8, 4));
    assert_eq!(at(4, 0, 0), m(7, 11));
    assert_eq!(at(4, 3, 3), m(4, 8));
    assert_eq!(at(5, 0, 0), m(4, 4));
    assert_eq!(at(5, 3, 3), m(7, 7));
}

#[test]
fn rand_is_msvc() {
    let mut r = human_head::demo::Rand(1);
    assert_eq!([r.rand(), r.rand(), r.rand()], [41, 18467, 6334]);
}

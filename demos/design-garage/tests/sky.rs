use design_garage::scene::{Lens, Sky};

#[test]
fn default_scene_sky_matches_saved_values() {
    // Default.sf: sunPhi 3.255385, sunTheta 0.553357, turbidity 4.128.
    let s = Sky::new(3.255385, 0.553357, 4.128);
    let d = s.sun_direction();
    println!(
        "dir {d:?} c0 {:?} c2 {:?} inv {:?}",
        s.c[0], s.c[2], s.inv_divisor_yxy
    );
    let c = s.sun_color();
    println!("sun {c:?}");
    assert!(
        (d[0] - -0.059674).abs() < 1e-5
            && (d[1] - 0.850765).abs() < 1e-5
            && (d[2] - -0.522147).abs() < 1e-5
    );
    let want = [1456332.75f32, 1183805.25, 939426.75];
    for k in 0..3 {
        assert!(
            (c[k] / want[k] - 1.0).abs() < 1e-4,
            "sun {k}: {} vs {}",
            c[k],
            want[k]
        );
    }
    let inv = [7144.657715f32, 0.303781, 0.318532];
    for k in 0..3 {
        assert!(
            (s.inv_divisor_yxy[k] / inv[k] - 1.0).abs() < 1e-4,
            "inv {k}"
        );
    }
    let l = Lens {
        focal_length: 7.807960,
        f_number: 11.198,
        focus: 1101.566162,
    };
    assert!((l.sensor_distance() - 7.863698).abs() < 1e-4);
    assert!((l.lens_radius() - 1.507514).abs() < 1e-4);
}

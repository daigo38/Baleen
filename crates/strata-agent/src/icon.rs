pub fn tray_icon_rgba(size: u32) -> Vec<u8> {
    let s = size as f64;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let (red, green, blue) = if cfg!(target_os = "macos") {
        (0u8, 0u8, 0u8)
    } else {
        (232u8, 241u8, 255u8)
    };
    let body_half = s * 0.30;
    let body_radius = s * 0.08;
    let pin_y = [-0.18 * s, -0.06 * s, 0.06 * s, 0.18 * s];
    let pin_thickness = (s / 11.0).max(1.0);
    let pin_inner = body_half - 1.0;
    let pin_outer = s * 0.43;
    for y in 0..size {
        for x in 0..size {
            let px = x as f64 - (s - 1.0) / 2.0;
            let py = y as f64 - (s - 1.0) / 2.0;
            let ax = px.abs();
            let ay = py.abs();
            let corner = body_half - body_radius;
            let inside_body = if ax <= corner || ay <= corner {
                ax <= body_half && ay <= body_half
            } else {
                (ax - corner).powi(2) + (ay - corner).powi(2) <= body_radius.powi(2)
            };
            let mut inside_pin = false;
            for center in pin_y {
                if (py - center).abs() <= pin_thickness / 2.0
                    && ax >= pin_inner
                    && ax <= pin_outer
                {
                    inside_pin = true;
                }
            }
            if inside_body || inside_pin {
                let index = ((y * size + x) * 4) as usize;
                rgba[index] = red;
                rgba[index + 1] = green;
                rgba[index + 2] = blue;
                rgba[index + 3] = 255;
            }
        }
    }
    rgba
}

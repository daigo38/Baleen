//! Menu bar / system tray glyph: a monochrome version of the app icon (an arched jaw with
//! baleen plates hanging from it). On macOS it is used as a template image, so only alpha matters.

const SLATS: usize = 5;
const SLAT_SPAN: f64 = 0.66;
const SLAT_GAP: f64 = 0.055;
const JAW_HALF: f64 = 0.055;
const JAW_LEFT: f64 = 0.14;
const JAW_RIGHT: f64 = 0.86;
const JAW_TO_SLAT: f64 = 0.06;
const SUBSAMPLES: u32 = 4;

/// Centerline of the jaw arch, highest in the middle.
fn jaw_center(x: f64) -> f64 {
    0.175 + 0.40 * (x - 0.5).powi(2)
}

fn inside_jaw(x: f64, y: f64) -> bool {
    let cap = |cx: f64| (x - cx).powi(2) + (y - jaw_center(cx)).powi(2) <= JAW_HALF.powi(2);
    (JAW_LEFT..=JAW_RIGHT).contains(&x) && (y - jaw_center(x)).abs() <= JAW_HALF
        || cap(JAW_LEFT)
        || cap(JAW_RIGHT)
}

fn inside_slat(x: f64, y: f64) -> bool {
    let width = (SLAT_SPAN - SLAT_GAP * (SLATS - 1) as f64) / SLATS as f64;
    let left = 0.5 - SLAT_SPAN / 2.0;
    let offset = x - left;
    if offset < 0.0 || offset > SLAT_SPAN {
        return false;
    }
    let pitch = width + SLAT_GAP;
    let index = (offset / pitch).floor();
    let local = offset - index * pitch;
    if local > width {
        return false;
    }
    let center = left + index * pitch + width / 2.0;
    let top = jaw_center(x) + JAW_HALF + JAW_TO_SLAT;
    // Slat bottoms trace an ellipse, so the middle plates hang longest.
    let reach = (center - 0.5) / (SLAT_SPAN / 2.0 + 0.06);
    let bottom = 0.475 + 0.40 * (1.0 - reach * reach).max(0.0).sqrt();
    let radius = width / 2.0;
    if y < top || y > bottom {
        return false;
    }
    y <= bottom - radius
        || (x - center).powi(2) + (y - (bottom - radius)).powi(2) <= radius * radius
}

/// Renders the glyph as straight RGBA, anti-aliased by supersampling.
pub fn tray_icon_rgba(size: u32) -> Vec<u8> {
    let (red, green, blue) = if cfg!(target_os = "macos") {
        (0u8, 0u8, 0u8)
    } else {
        (232u8, 241u8, 255u8)
    };
    let s = size as f64;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for py in 0..size {
        for px in 0..size {
            let mut hits = 0u32;
            for sy in 0..SUBSAMPLES {
                for sx in 0..SUBSAMPLES {
                    let x = (px as f64 + (sx as f64 + 0.5) / SUBSAMPLES as f64) / s;
                    let y = (py as f64 + (sy as f64 + 0.5) / SUBSAMPLES as f64) / s;
                    if inside_jaw(x, y) || inside_slat(x, y) {
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                let index = ((py * size + px) * 4) as usize;
                rgba[index] = red;
                rgba[index + 1] = green;
                rgba[index + 2] = blue;
                rgba[index + 3] = (hits * 255 / (SUBSAMPLES * SUBSAMPLES)) as u8;
            }
        }
    }
    rgba
}

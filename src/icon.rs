//! Screench's glyph, four corner brackets around a dot, rendered in code.
//! No dependencies: also compiled into build.rs to make the .exe icon.

/// Coverage mask (true = ink) for an `s`×`s` glyph, row-major.
/// Rounded per size rather than scaled, so every size stays pixel-crisp.
pub fn glyph(s: i32) -> Vec<bool> {
    let round = |v: f64| v.round() as i32;
    let t = round(s as f64 / 8.0).max(1); // stroke
    let m = round(s as f64 / 16.0); // margin
    let len = s * 3 / 8; // bracket arm, rounded down so arms never meet
    let mut c = round(s as f64 / 4.0); // centre dot
    if (s - c) % 2 != 0 {
        c += 1; // keep the dot exactly centred
    }
    let o = (s - c) / 2;
    let mut out = Vec::with_capacity((s * s) as usize);
    for y in 0..s {
        for x in 0..s {
            // Fold into the top-left quadrant: one bracket, mirrored four ways.
            let fx = x.min(s - 1 - x);
            let fy = y.min(s - 1 - y);
            let arm = |a: i32, b: i32| (m..m + t).contains(&a) && (m..m + len).contains(&b);
            let bracket = arm(fy, fx) || arm(fx, fy);
            let dot = (o..o + c).contains(&x) && (o..o + c).contains(&y);
            out.push(bracket || dot);
        }
    }
    out
}

/// Window/app icon: the glyph in white on a dark rounded square, so it
/// reads on both light and dark title bars. Straight-alpha RGBA.
pub fn app_icon_rgba(size: u32) -> Vec<u8> {
    let s = size as i32;
    let inner = (s * 3 / 4) & !1; // even, so the glyph stays centred
    let off = (s - inner) / 2;
    let ink = glyph(inner);
    let radius = s as f32 * 0.22;
    let mut out = Vec::with_capacity((s * s * 4) as usize);
    for y in 0..s {
        for x in 0..s {
            // Coverage of the rounded square, antialiased over one pixel.
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let cx = px.clamp(radius, s as f32 - radius);
            let cy = py.clamp(radius, s as f32 - radius);
            let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let alpha = (radius - dist + 0.5).clamp(0.0, 1.0);
            let (gx, gy) = (x - off, y - off);
            let is_ink = (0..inner).contains(&gx)
                && (0..inner).contains(&gy)
                && ink[(gy * inner + gx) as usize];
            let c = if is_ink { 0xFF } else { 0x20 };
            out.extend_from_slice(&[c, c, c, (alpha * 255.0).round() as u8]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(s: i32) -> String {
        crate::icon::glyph(s)
            .chunks(s as usize)
            .map(|row| {
                row.iter()
                    .map(|&p| if p { '#' } else { '.' })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn glyph_16() {
        let expected = "\
................
.######..######.
.######..######.
.##..........##.
.##..........##.
.##..........##.
.##...####...##.
......####......
......####......
.##...####...##.
.##..........##.
.##..........##.
.##..........##.
.######..######.
.######..######.
................";
        assert_eq!(render(16), expected);
    }

    #[test]
    fn bracket_arms_never_touch() {
        for s in 12..=64 {
            let g = glyph(s);
            let gap_row = |y: i32| (0..s).filter(|&x| g[(y * s + x) as usize]).count();
            // The top edge row holding the horizontal arms must have a gap in the middle.
            let top = (0..s).find(|&y| gap_row(y) > 0).unwrap();
            assert!(!g[(top * s + s / 2) as usize], "size {s}: arms meet");
        }
    }

    #[test]
    fn glyph_symmetric_at_common_sizes() {
        for s in [16, 20, 24, 32, 40, 48] {
            let g = crate::icon::glyph(s);
            let at = |x: i32, y: i32| g[(y * s + x) as usize];
            for y in 0..s {
                for x in 0..s {
                    assert_eq!(at(x, y), at(s - 1 - x, y), "size {s} not mirror-symmetric");
                    assert_eq!(at(x, y), at(x, s - 1 - y), "size {s} not flip-symmetric");
                }
            }
        }
    }
}

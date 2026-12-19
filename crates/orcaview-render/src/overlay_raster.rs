use glam::Vec3;
use orcaview_core::{PinnedMeasurement, Structure, TrackballCamera};

/// A resolved 3D measurement overlay ready to be composited onto an exported high-res PNG.
#[derive(Debug, Clone)]
pub struct ExportOverlay {
    pub segments: Vec<(Vec3, Vec3, bool)>, // (a, b, dashed)
    pub label_anchor: Vec3,
    pub text: String,
    pub color: [u8; 3],
}

/// Snapshot all pinned measurements from `structure` into world-space export overlays.
pub fn build_export_overlays(
    structure: &Structure,
    pinned: &[PinnedMeasurement],
) -> Vec<ExportOverlay> {
    let mut out = Vec::new();
    for m in pinned {
        let Some(raw_text) = m.format_value(structure) else {
            continue;
        };
        // Replace Å with ASCII 'A' for crisp pixel-font rendering
        let text = raw_text.replace('Å', "A");
        match *m {
            PinnedMeasurement::Distance(a, b) => {
                if let (Some(pa), Some(pb)) = (
                    structure.atom(a).map(|x| x.position),
                    structure.atom(b).map(|x| x.position),
                ) {
                    out.push(ExportOverlay {
                        segments: vec![(pa, pb, true)],
                        label_anchor: (pa + pb) * 0.5,
                        text,
                        color: [40, 210, 250],
                    });
                }
            }
            PinnedMeasurement::Angle(a, b, c) => {
                if let (Some(pa), Some(pb), Some(pc)) = (
                    structure.atom(a).map(|x| x.position),
                    structure.atom(b).map(|x| x.position),
                    structure.atom(c).map(|x| x.position),
                ) {
                    let dir = ((pa - pb).normalize_or_zero() + (pc - pb).normalize_or_zero())
                        .normalize_or_zero();
                    out.push(ExportOverlay {
                        segments: vec![(pa, pb, true), (pb, pc, true)],
                        label_anchor: pb + dir * 0.65,
                        text,
                        color: [245, 195, 45],
                    });
                }
            }
            PinnedMeasurement::Dihedral(a, b, c, d) => {
                if let (Some(pa), Some(pb), Some(pc), Some(pd)) = (
                    structure.atom(a).map(|x| x.position),
                    structure.atom(b).map(|x| x.position),
                    structure.atom(c).map(|x| x.position),
                    structure.atom(d).map(|x| x.position),
                ) {
                    out.push(ExportOverlay {
                        segments: vec![(pa, pb, true), (pb, pc, false), (pc, pd, true)],
                        label_anchor: (pb + pc) * 0.5,
                        text,
                        color: [225, 100, 245],
                    });
                }
            }
        }
    }
    out
}

/// Composite dashed/solid measurement lines and crisp auto-scaled pill labels directly onto an RGBA8 image.
pub fn composite_overlays_on_rgba(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    camera: &TrackballCamera,
    overlays: &[ExportOverlay],
) {
    if overlays.is_empty() || width == 0 || height == 0 {
        return;
    }
    let w = width as f32;
    let h = height as f32;
    let aspect = w / h.max(1.0);
    let vp = camera.projection_matrix(aspect) * camera.view_matrix();

    let project = |world: Vec3| -> Option<(f32, f32)> {
        let clip = vp.project_point3(world);
        if clip.z < 0.0 || clip.z > 1.0 {
            return None;
        }
        let sx = (clip.x + 1.0) * 0.5 * w;
        let sy = (1.0 - clip.y) * 0.5 * h;
        Some((sx, sy))
    };

    // Scale typography cleanly for 1080p / 2K / 4K / 8K exports
    let scale = ((height as f32 / 720.0).round() as i32).clamp(2, 10);
    let line_thickness = (scale / 2).max(1);

    for ov in overlays {
        for &(wa, wb, dashed) in &ov.segments {
            if let (Some(pa), Some(pb)) = (project(wa), project(wb)) {
                draw_line(
                    rgba,
                    width,
                    height,
                    pa,
                    pb,
                    ov.color,
                    line_thickness,
                    dashed,
                    (scale * 5) as f32,
                );
            }
        }
        if let Some((lx, ly)) = project(ov.label_anchor) {
            draw_pill_text(
                rgba,
                width,
                height,
                lx.round() as i32,
                (ly - (scale * 7) as f32).round() as i32,
                &ov.text,
                scale,
                ov.color,
            );
        }
    }
}

#[inline]
fn blend_pixel(rgba: &mut [u8], width: u32, height: u32, x: i32, y: i32, color: [u8; 4]) {
    if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
        return;
    }
    let idx = ((y as u32 * width + x as u32) * 4) as usize;
    let sa = color[3] as f32 / 255.0;
    let da = rgba[idx + 3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-5 {
        return;
    }
    for c in 0..3 {
        let sc = color[c] as f32;
        let dc = rgba[idx + c] as f32;
        let out_c = (sc * sa + dc * da * (1.0 - sa)) / out_a;
        rgba[idx + c] = out_c.round().clamp(0.0, 255.0) as u8;
    }
    rgba[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

#[allow(clippy::too_many_arguments)]
fn draw_line(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    a: (f32, f32),
    b: (f32, f32),
    color: [u8; 3],
    thickness: i32,
    dashed: bool,
    dash_px: f32,
) {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1.0 {
        return;
    }
    let steps = len.ceil() as i32;
    for s in 0..=steps {
        let dist = s as f32;
        if dashed && ((dist / dash_px).floor() as i32) % 2 == 1 {
            continue;
        }
        let t = dist / len;
        let px = (a.0 + dx * t).round() as i32;
        let py = (a.1 + dy * t).round() as i32;
        for oy in -thickness..=thickness {
            for ox in -thickness..=thickness {
                if ox * ox + oy * oy <= thickness * thickness + 1 {
                    blend_pixel(rgba, width, height, px + ox, py + oy, [color[0], color[1], color[2], 240]);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pill_text(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    cx: i32,
    cy: i32,
    text: &str,
    scale: i32,
    border: [u8; 3],
) {
    let char_w = 6 * scale;
    let char_h = 7 * scale;
    let text_w = (text.chars().count() as i32) * char_w - scale;
    let pad_x = 4 * scale;
    let pad_y = 3 * scale;
    let box_w = text_w + pad_x * 2;
    let box_h = char_h + pad_y * 2;
    let x0 = cx - box_w / 2;
    let y0 = cy - box_h / 2;

    // Background pill + border
    for y in y0..(y0 + box_h) {
        for x in x0..(x0 + box_w) {
            let is_border = x < x0 + scale
                || x >= x0 + box_w - scale
                || y < y0 + scale
                || y >= y0 + box_h - scale;
            let col = if is_border {
                [border[0], border[1], border[2], 245]
            } else {
                [18, 22, 28, 225]
            };
            blend_pixel(rgba, width, height, x, y, col);
        }
    }

    // Crisp 5x7 glyph rendering
    let mut cursor_x = x0 + pad_x;
    let cursor_y = y0 + pad_y;
    for ch in text.chars() {
        let glyph = glyph_5x7(ch);
        for (row, &bits) in glyph.iter().enumerate() {
            for col in 0..5 {
                if (bits & (1 << (4 - col))) != 0 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            blend_pixel(
                                rgba,
                                width,
                                height,
                                cursor_x + col * scale + sx,
                                cursor_y + (row as i32) * scale + sy,
                                [255, 255, 255, 255],
                            );
                        }
                    }
                }
            }
        }
        cursor_x += char_w;
    }
}

/// Minimal crisp 5x7 bitmap font covering measurement numerals & units (`0-9`, `.`, `-`, `+`, `°`, `A`, ` `).
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '°' => [0x0C, 0x12, 0x12, 0x0C, 0x00, 0x00, 0x00],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        _ => [0x00; 7],
    }
}

//! Software rasterizer for the indicator pointer and click ripple.

pub type Rgba = [u8; 4];

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width * height * 4],
        }
    }

    /// Source-over blend one straight-alpha pixel, scaled by coverage.
    pub fn blend(&mut self, x: i32, y: i32, color: Rgba, coverage: f32) {
        if x < 0 || y < 0 {
            return;
        }
        let (x, y) = (x as usize, y as usize);
        if x >= self.width || y >= self.height || coverage <= 0.0 {
            return;
        }
        let index = (y * self.width + x) * 4;
        let source_a = f32::from(color[3]) / 255.0 * coverage.clamp(0.0, 1.0);
        let destination_a = f32::from(self.pixels[index + 3]) / 255.0;
        let output_a = source_a + destination_a * (1.0 - source_a);
        if output_a <= f32::EPSILON {
            self.pixels[index..index + 4].fill(0);
            return;
        }
        for (channel, &source) in color.iter().take(3).enumerate() {
            let value = (f32::from(source) * source_a
                + f32::from(self.pixels[index + channel]) * destination_a * (1.0 - source_a))
                / output_a;
            self.pixels[index + channel] = value.round().clamp(0.0, 255.0) as u8;
        }
        self.pixels[index + 3] = (output_a * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    pub fn into_rgba(self) -> Vec<u8> {
        self.pixels
    }
}

fn rounded_distance(px: f32, py: f32, x: f32, y: f32, width: f32, height: f32, radius: f32) -> f32 {
    let half_w = width / 2.0;
    let half_h = height / 2.0;
    let radius = radius.min(half_w).min(half_h).max(0.0);
    let qx = (px - (x + half_w)).abs() - (half_w - radius);
    let qy = (py - (y + half_h)).abs() - (half_h - radius);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    outside + qx.max(qy).min(0.0) - radius
}

pub fn rounded_coverage(
    px: f32,
    py: f32,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
) -> f32 {
    (0.5 - rounded_distance(px, py, x, y, width, height, radius)).clamp(0.0, 1.0)
}

/// Fill a rounded rectangle with analytic edge coverage.
pub fn rounded_rect(
    canvas: &mut Canvas,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    color: Rgba,
) {
    let left = x.floor().max(0.0) as i32;
    let top = y.floor().max(0.0) as i32;
    let right = (x + width).ceil().min(canvas.width as f32) as i32;
    let bottom = (y + height).ceil().min(canvas.height as f32) as i32;
    for py in top..bottom {
        for px in left..right {
            let distance = rounded_distance(
                px as f32 + 0.5,
                py as f32 + 0.5,
                x,
                y,
                width,
                height,
                radius,
            );
            let coverage = (0.5 - distance).clamp(0.0, 1.0);
            if coverage > 0.0 {
                canvas.blend(px, py, color, coverage);
            }
        }
    }
}

pub fn fill_circle(canvas: &mut Canvas, cx: f32, cy: f32, radius: f32, color: Rgba) {
    let left = (cx - radius - 1.0).floor().max(0.0) as i32;
    let top = (cy - radius - 1.0).floor().max(0.0) as i32;
    let right = (cx + radius + 1.0).ceil().min(canvas.width as f32) as i32;
    let bottom = (cy + radius + 1.0).ceil().min(canvas.height as f32) as i32;
    for y in top..bottom {
        for x in left..right {
            let distance = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) - radius;
            let coverage = (0.5 - distance).clamp(0.0, 1.0);
            if coverage > 0.0 {
                canvas.blend(x, y, color, coverage);
            }
        }
    }
}

/// A concentric outline extending inward from `radius`.
pub fn stroke_circle(canvas: &mut Canvas, cx: f32, cy: f32, radius: f32, width: f32, color: Rgba) {
    let left = (cx - radius - 1.0).floor().max(0.0) as i32;
    let top = (cy - radius - 1.0).floor().max(0.0) as i32;
    let right = (cx + radius + 1.0).ceil().min(canvas.width as f32) as i32;
    let bottom = (cy + radius + 1.0).ceil().min(canvas.height as f32) as i32;
    for y in top..bottom {
        for x in left..right {
            let distance = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
            let outer = (0.5 - (distance - radius)).clamp(0.0, 1.0);
            let inner = (distance - (radius - width) + 0.5).clamp(0.0, 1.0);
            let coverage = outer * inner;
            if coverage > 0.0 {
                canvas.blend(x, y, color, coverage);
            }
        }
    }
}

/// A line with a square-ish brush, used for the three resize-grip marks.
pub fn line(canvas: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: Rgba) {
    let half = width.max(1.0) / 2.0;
    let left = (x0.min(x1) - half - 1.0).floor().max(0.0) as i32;
    let top = (y0.min(y1) - half - 1.0).floor().max(0.0) as i32;
    let right = (x0.max(x1) + half + 1.0).ceil().min(canvas.width as f32) as i32;
    let bottom = (y0.max(y1) + half + 1.0).ceil().min(canvas.height as f32) as i32;
    let dx = x1 - x0;
    let dy = y1 - y0;
    let length_squared = dx * dx + dy * dy;
    for y in top..bottom {
        for x in left..right {
            let px = x as f32 + 0.5 - x0;
            let py = y as f32 + 0.5 - y0;
            let t = if length_squared > 0.0 {
                ((px * dx + py * dy) / length_squared).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let distance = (px - t * dx).hypot(py - t * dy);
            let coverage = (half + 0.5 - distance).clamp(0.0, 1.0);
            if coverage > 0.0 {
                canvas.blend(x, y, color, coverage);
            }
        }
    }
}

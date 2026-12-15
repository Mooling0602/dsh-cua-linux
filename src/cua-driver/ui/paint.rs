//! Small software rasterizer for the two overlay surfaces.
use fontdue::{Font, FontSettings};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
};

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

fn walk_fonts(root: &Path, recursive: bool, found: &mut Vec<PathBuf>) {
    let mut queue = VecDeque::from([(root.to_owned(), 0u8)]);
    while let Some((directory, depth)) = queue.pop_front() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && recursive && depth < 10 {
                queue.push_back((path, depth + 1));
            } else if kind.is_file()
                && path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| matches!(extension, "ttf" | "ttc"))
            {
                found.push(path);
            }
        }
    }
}

fn first_font(root: &Path, recursive: bool) -> Option<PathBuf> {
    let mut found = Vec::new();
    walk_fonts(root, recursive, &mut found);
    found.sort();
    found.into_iter().next()
}

/// A CJK-capable font file, respecting the preview's explicit override.
pub fn font_file() -> Option<PathBuf> {
    if let Some(chosen) = std::env::var_os("DSH_CUA_PREVIEW_FONT") {
        let chosen = PathBuf::from(chosen);
        if chosen.is_file() {
            return Some(chosen);
        }
    }
    if let Ok(output) = crate::capture::output(
        std::process::Command::new("fc-match").args(["-f", "%{file}", "sans-serif:lang=zh-cn"]),
        16 * 1024,
        std::time::Duration::from_secs(2),
        &|| Ok(()),
    ) {
        if let Ok(text) = String::from_utf8(output) {
            let path = PathBuf::from(text.trim());
            if path.is_file() {
                return Some(path);
            }
        }
    }
    let store = Path::new("/nix/store");
    if let Ok(entries) = fs::read_dir(store) {
        let mut profiles: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.contains("sarasa")
                    || name.contains("source-han")
                    || name.contains("noto-fonts-cjk")
                {
                    Some(entry.path().join("share/fonts"))
                } else {
                    None
                }
            })
            .collect();
        profiles.sort();
        for fonts in profiles {
            if let Some(font) = first_font(&fonts, true) {
                return Some(font);
            }
        }
    }
    for root in [
        "/etc/profiles",
        "/run/current-system/sw/share/fonts",
        "/usr/share/fonts",
    ] {
        let root = Path::new(root);
        if root.ends_with("profiles") {
            if let Ok(entries) = fs::read_dir(root) {
                let mut profiles: Vec<PathBuf> = entries
                    .flatten()
                    .map(|entry| entry.path().join("share/fonts"))
                    .collect();
                profiles.sort();
                for fonts in profiles {
                    if let Some(font) = first_font(&fonts, true) {
                        return Some(font);
                    }
                }
            }
        } else if let Some(font) = first_font(root, true) {
            return Some(font);
        }
    }
    None
}

pub fn load_font() -> Option<Font> {
    let bytes = fs::read(font_file()?).ok()?;
    Font::from_bytes(bytes, FontSettings::default()).ok()
}

/// Draw one line of text with an ascender-top anchor, returning its advance.
pub fn text(
    canvas: &mut Canvas,
    font: &Font,
    value: &str,
    x: f32,
    top: f32,
    px: f32,
    color: Rgba,
) -> f32 {
    let px = px.max(1.0);
    let ascent = font
        .horizontal_line_metrics(px)
        .map(|metrics| metrics.ascent)
        .unwrap_or(px * 0.8);
    let baseline = top + ascent;
    let mut pen = x;
    for character in value.chars() {
        let (metrics, bitmap) = font.rasterize(character, px);
        if metrics.width > 0 && metrics.height > 0 {
            let gx = pen.round() as i32 + metrics.xmin;
            let gy = baseline.round() as i32 - metrics.ymin - metrics.height as i32;
            for row in 0..metrics.height {
                for column in 0..metrics.width {
                    let coverage = f32::from(bitmap[row * metrics.width + column]) / 255.0;
                    if coverage > 0.0 {
                        canvas.blend(gx + column as i32, gy + row as i32, color, coverage);
                    }
                }
            }
        }
        pen += metrics.advance_width;
    }
    pen - x
}

pub fn text_width(font: &Font, value: &str, px: f32) -> f32 {
    value
        .chars()
        .map(|character| font.rasterize(character, px).0.advance_width)
        .sum()
}

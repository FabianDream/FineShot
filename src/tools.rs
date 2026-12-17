use image::RgbaImage;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, PixmapMut, Rect, Stroke, Transform,
};

use crate::capture::VirtualCapture;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolKind {
    Select,
    Pen,
    Line,
    Arrow,
    Rect,
    Blur,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SwatchColor {
    pub name: &'static str,
    pub rgba: [u8; 4],
}

pub const PALETTE: [SwatchColor; 7] = [
    SwatchColor { name: "Red", rgba: [255, 24, 36, 255] },
    SwatchColor { name: "Crimson", rgba: [255, 0, 85, 255] },
    SwatchColor { name: "Yellow", rgba: [250, 204, 21, 255] },
    SwatchColor { name: "Green", rgba: [34, 197, 94, 255] },
    SwatchColor { name: "Cyan", rgba: [34, 211, 238, 255] },
    SwatchColor { name: "White", rgba: [255, 255, 255, 255] },
    SwatchColor { name: "Black", rgba: [17, 24, 39, 255] },
];

pub const STROKE_WIDTHS: [f32; 3] = [2.5, 5.0, 9.0];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl PixelRect {
    pub fn from_points(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        let min_x = x0.min(x1);
        let min_y = y0.min(y1);
        let max_x = x0.max(x1);
        let max_y = y0.max(y1);
        Self {
            x: min_x,
            y: min_y,
            w: max_x - min_x,
            h: max_y - min_y,
        }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }

    pub fn intersects(&self, other: PixelRect) -> bool {
        self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }

    pub fn clamped_to(self, max_w: i32, max_h: i32) -> Self {
        let x0 = self.x.clamp(0, max_w);
        let y0 = self.y.clamp(0, max_h);
        let x1 = self.right().clamp(0, max_w);
        let y1 = self.bottom().clamp(0, max_h);
        Self {
            x: x0,
            y: y0,
            w: (x1 - x0).max(0),
            h: (y1 - y0).max(0),
        }
    }
}

/// Immutable annotation command stored in the undo history stack.
#[derive(Clone, Debug)]
pub enum Annotation {
    Pen {
        points: Vec<(f32, f32)>,
        color: [u8; 4],
        width: f32,
    },
    Line {
        start: (f32, f32),
        end: (f32, f32),
        color: [u8; 4],
        width: f32,
    },
    Arrow {
        start: (f32, f32),
        end: (f32, f32),
        color: [u8; 4],
        width: f32,
    },
    Rect {
        start: (f32, f32),
        end: (f32, f32),
        color: [u8; 4],
        width: f32,
    },
    Blur {
        start: (f32, f32),
        end: (f32, f32),
        radius: usize,
    },
}

/// Immutable command stack for annotations and undo support.
#[derive(Default)]
pub struct AnnotationStack {
    pub items: Vec<Annotation>,
    pub active: Option<Annotation>,
}

impl AnnotationStack {
    pub fn push(&mut self, ann: Annotation) {
        self.items.push(ann);
    }

    pub fn undo(&mut self) -> bool {
        if self.active.is_some() {
            self.active = None;
            return true;
        }
        self.items.pop().is_some()
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.active = None;
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.active.is_none()
    }
}

/// Reuse the horizontal rows still needed by the vertical window and its RGB sums.
#[derive(Default)]
pub struct BlurScratch {
    rows: Vec<[u8; 3]>,
    sums: Vec<[u32; 3]>,
}

impl BlurScratch {
    /// Frees internal scratch allocations when annotations are cleared or idle.
    pub fn release(&mut self) {
        *self = Self::default();
    }
}

/// Extracts `sel` from `capture`'s per-monitor XRGB buffers into an `RgbaImage` and
/// composites all committed (and optional active) annotations.
pub fn composite_region(
    capture: &VirtualCapture,
    sel: PixelRect,
    items: &[Annotation],
    active: Option<&Annotation>,
) -> RgbaImage {
    let mut blur_scratch = BlurScratch::default();
    composite_region_with_scratch(capture, sel, items, active, &mut blur_scratch)
}

/// Same as `composite_region`, reusing `blur_scratch` across repeated calls.
pub fn composite_region_with_scratch(
    capture: &VirtualCapture,
    sel: PixelRect,
    items: &[Annotation],
    active: Option<&Annotation>,
    blur_scratch: &mut BlurScratch,
) -> RgbaImage {
    let mut out = RgbaImage::default();
    composite_region_into(capture, sel, items, active, blur_scratch, &mut out);
    out
}

/// Same as `composite_region_with_scratch`, reusing `out`'s allocation when dimensions match.
pub fn composite_region_into(
    capture: &VirtualCapture,
    sel: PixelRect,
    items: &[Annotation],
    active: Option<&Annotation>,
    blur_scratch: &mut BlurScratch,
    out: &mut RgbaImage,
) {
    let sel = sel.clamped_to(capture.width as i32, capture.height as i32);
    let w = sel.w.max(1) as u32;
    let h = sel.h.max(1) as u32;
    if out.dimensions() != (w, h) {
        *out = RgbaImage::new(w, h);
    } else if sel.w <= 0
        || sel.h <= 0
        || !capture.monitors.iter().any(|m| {
            sel.x >= m.bounds.x
                && sel.y >= m.bounds.y
                && sel.right() <= m.bounds.right()
                && sel.bottom() <= m.bounds.bottom()
        })
    {
        out.as_mut().fill(0);
    }

    if sel.w > 0 && sel.h > 0 {
        capture.copy_rect_to_rgba(sel, out.as_mut());
    }

    apply_annotations_onto_with_scratch(
        out,
        sel.x as f32,
        sel.y as f32,
        items,
        active,
        blur_scratch,
    );
}

/// Applies committed and optional active annotations onto an existing `RgbaImage`
/// using `blur_scratch` to avoid per-frame allocations during Blur dragging.
pub fn apply_annotations_onto_with_scratch(
    target: &mut RgbaImage,
    offset_x: f32,
    offset_y: f32,
    items: &[Annotation],
    active: Option<&Annotation>,
    blur_scratch: &mut BlurScratch,
) {
    let w = target.width();
    let h = target.height();
    if w == 0 || h == 0 {
        return;
    }

    for ann in items.iter().chain(active) {
        match ann {
            Annotation::Blur { start, end, radius } => {
                let x0 = (start.0.min(end.0) - offset_x).floor() as i32;
                let y0 = (start.1.min(end.1) - offset_y).floor() as i32;
                let x1 = (start.0.max(end.0) - offset_x).ceil() as i32;
                let y1 = (start.1.max(end.1) - offset_y).ceil() as i32;
                let rect = PixelRect::from_points(x0, y0, x1, y1).clamped_to(w as i32, h as i32);
                if rect.w > 1 && rect.h > 1 {
                    apply_privacy_blur_with_scratch(target, rect, *radius, blur_scratch);
                }
            }
            _ => {
                if let Some(mut pixmap) = PixmapMut::from_bytes(target.as_mut(), w, h) {
                    draw_vector_annotation(&mut pixmap, ann, offset_x, offset_y);
                }
            }
        }
    }
}

/// Draws a single line segment onto `target` with round caps (used for O(1) incremental Pen dragging).
pub fn draw_pen_segment(
    target: &mut RgbaImage,
    p0: (f32, f32),
    p1: (f32, f32),
    offset_x: f32,
    offset_y: f32,
    color: [u8; 4],
    width: f32,
) {
    let (w, h) = target.dimensions();
    if w == 0 || h == 0 {
        return;
    }
    if let Some(mut pixmap) = PixmapMut::from_bytes(target.as_mut(), w, h) {
        let paint = make_paint(color);
        let mut pb = PathBuilder::with_capacity(2, 2);
        pb.move_to(p0.0 - offset_x, p0.1 - offset_y);
        pb.line_to(p1.0 - offset_x, p1.1 - offset_y);
        if let Some(path) = pb.finish() {
            let stroke = Stroke {
                width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }
}

/// Convenience wrapper for `apply_privacy_blur_with_scratch`.
#[allow(dead_code)]
pub fn apply_privacy_blur(img: &mut RgbaImage, rect: PixelRect, radius: usize) {
    let mut scratch = BlurScratch::default();
    apply_privacy_blur_with_scratch(img, rect, radius, &mut scratch);
}

#[inline]
fn div_win(sum: u32, win: u32, recip: u64) -> u8 {
    if win < 4096 {
        ((sum as u64 * recip) >> 32) as u8
    } else {
        (sum / win) as u8
    }
}

/// Horizontal box filter with edge extension. Round to RGB8 here, not after
/// the vertical pass: the intermediate rounding is part of the blur's output.
fn blur_row(src: &[[u8; 4]], dst: &mut [[u8; 3]], r: usize, win: u32, recip: u64) {
    let last = src.len() - 1;
    let right = r.min(last);
    let mut sum = [0u32; 3];
    for c in 0..3 {
        sum[c] = src[0][c] as u32 * r as u32 + src[last][c] as u32 * (r - right) as u32;
    }
    for pixel in &src[..=right] {
        for c in 0..3 {
            sum[c] += pixel[c] as u32;
        }
    }

    for (x, pixel) in dst.iter_mut().enumerate() {
        *pixel = sum.map(|s| div_win(s, win, recip));
        let outgoing = src[x.saturating_sub(r)];
        let incoming = src[(x + r + 1).min(last)];
        for c in 0..3 {
            sum[c] = sum[c] + incoming[c] as u32 - outgoing[c] as u32;
        }
    }
}

/// Two separable box blurs in place. The scratch size depends on the window
/// height rather than the area of the selection.
pub fn apply_privacy_blur_with_scratch(
    img: &mut RgbaImage,
    rect: PixelRect,
    radius: usize,
    scratch: &mut BlurScratch,
) {
    let rect = rect.clamped_to(img.width() as i32, img.height() as i32);
    if rect.w <= 1 || rect.h <= 1 {
        return;
    }

    let rw = rect.w as usize;
    let rh = rect.h as usize;
    let stride = img.width() as usize;
    let origin = rect.y as usize * stride + rect.x as usize;
    let r = radius.max(2);
    let win = (2 * r + 1) as u32;
    let recip = (1u64 << 32).div_ceil(win as u64);

    // One extra slot keeps the outgoing row intact while we filter the
    // incoming row. Short selections need only one slot per actual row.
    let slots = rh.min(win as usize + 1);
    scratch.rows.resize(slots * rw, [0; 3]);
    scratch.sums.resize(rw, [0; 3]);
    let rows = &mut scratch.rows;
    let sums = &mut scratch.sums;
    let (pixels, _) = img.as_mut().as_chunks_mut::<4>();
    let source = |y: usize| {
        let start = origin + y * stride;
        start..start + rw
    };
    let slot = |y: usize| {
        let start = (y % slots) * rw;
        start..start + rw
    };

    for _ in 0..2 {
        // Prime the first vertical window, repeating edge rows when it
        // extends above or below the selection.
        sums.fill([0; 3]);
        for y in 0..=r.min(rh - 1) {
            let row = &mut rows[slot(y)];
            blur_row(&pixels[source(y)], row, r, win, recip);
            let copies = if y == 0 {
                r + 1
            } else if y == rh - 1 {
                r - y + 1
            } else {
                1
            };
            for (sum, &v) in sums.as_flattened_mut().iter_mut().zip(row.as_flattened()) {
                *sum += v as u32 * copies as u32;
            }
        }

        for y in 0..rh {
            if y > 0 {
                let next = y + r;
                if next < rh {
                    blur_row(&pixels[source(next)], &mut rows[slot(next)], r, win, recip);
                }
                let outgoing = rows[slot((y - 1).saturating_sub(r))].as_flattened();
                let incoming = rows[slot(next.min(rh - 1))].as_flattened();
                for ((sum, &old), &new) in sums
                    .as_flattened_mut()
                    .iter_mut()
                    .zip(outgoing)
                    .zip(incoming)
                {
                    *sum = *sum + new as u32 - old as u32;
                }
            }

            // The horizontal copy of this row is already in the ring. No
            // later horizontal filter in this pass needs the original pixels.
            for (dst, &sum) in pixels[source(y)].iter_mut().zip(sums.iter()) {
                let [red, green, blue] = sum.map(|s| div_win(s, win, recip));
                *dst = [red, green, blue, 255];
            }
        }
    }
}

fn make_paint(rgba: [u8; 4]) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
    paint.anti_alias = true;
    paint
}

/// Renders a single vector annotation (`Pen`, `Line`, `Arrow`, `Rect`) onto `pixmap`.
pub fn draw_vector_annotation(
    pixmap: &mut PixmapMut,
    ann: &Annotation,
    offset_x: f32,
    offset_y: f32,
) {
    match ann {
        Annotation::Pen { points, color, width } => {
            if points.is_empty() {
                return;
            }
            let paint = make_paint(*color);
            // Move and final line use one point each; every interior
            // sample adds a quadratic with a control point and endpoint.
            let quads = points.len().saturating_sub(2);
            let mut pb = PathBuilder::with_capacity(2 + quads, 2 + 2 * quads);
            let p0 = (points[0].0 - offset_x, points[0].1 - offset_y);
            pb.move_to(p0.0, p0.1);
            if points.len() == 1 {
                pb.line_to(p0.0 + 0.1, p0.1 + 0.1);
            } else if points.len() == 2 {
                pb.line_to(points[1].0 - offset_x, points[1].1 - offset_y);
            } else {
                for i in 1..points.len() - 1 {
                    let cx = points[i].0 - offset_x;
                    let cy = points[i].1 - offset_y;
                    let nx = points[i + 1].0 - offset_x;
                    let ny = points[i + 1].1 - offset_y;
                    pb.quad_to(cx, cy, (cx + nx) * 0.5, (cy + ny) * 0.5);
                }
                let last = points[points.len() - 1];
                pb.line_to(last.0 - offset_x, last.1 - offset_y);
            }
            if let Some(path) = pb.finish() {
                let stroke = Stroke {
                    width: *width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
        Annotation::Line { start, end, color, width } => {
            let paint = make_paint(*color);
            let mut pb = PathBuilder::with_capacity(2, 2);
            pb.move_to(start.0 - offset_x, start.1 - offset_y);
            pb.line_to(end.0 - offset_x, end.1 - offset_y);
            if let Some(path) = pb.finish() {
                let stroke = Stroke {
                    width: *width,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
        Annotation::Arrow { start, end, color, width } => {
            let sx = start.0 - offset_x;
            let sy = start.1 - offset_y;
            let ex = end.0 - offset_x;
            let ey = end.1 - offset_y;
            let dx = ex - sx;
            let dy = ey - sy;
            let len = (dx * dx + dy * dy).sqrt();
            if len < 2.0 {
                return;
            }
            let ux = dx / len;
            let uy = dy / len;
            let px = -uy;
            let py = ux;

            let head_len = (*width * 3.6).clamp(14.0, 32.0).min(len * 0.65);
            let head_half_w = head_len * 0.48;
            let shaft_end_x = ex - ux * (head_len * 0.68);
            let shaft_end_y = ey - uy * (head_len * 0.68);

            let paint = make_paint(*color);
            let mut shaft_pb = PathBuilder::with_capacity(2, 2);
            shaft_pb.move_to(sx, sy);
            shaft_pb.line_to(shaft_end_x, shaft_end_y);
            if let Some(path) = shaft_pb.finish() {
                let stroke = Stroke {
                    width: *width,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }

            let base_x = ex - ux * head_len;
            let base_y = ey - uy * head_len;
            let notch_x = ex - ux * (head_len * 0.78);
            let notch_y = ey - uy * (head_len * 0.78);

            let mut head_pb = PathBuilder::with_capacity(5, 4);
            head_pb.move_to(ex, ey);
            head_pb.line_to(base_x + px * head_half_w, base_y + py * head_half_w);
            head_pb.line_to(notch_x, notch_y);
            head_pb.line_to(base_x - px * head_half_w, base_y - py * head_half_w);
            head_pb.close();
            if let Some(head_path) = head_pb.finish() {
                pixmap.fill_path(&head_path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        Annotation::Rect { start, end, color, width } => {
            let x0 = start.0.min(end.0) - offset_x;
            let y0 = start.1.min(end.1) - offset_y;
            let x1 = start.0.max(end.0) - offset_x;
            let y1 = start.1.max(end.1) - offset_y;
            if let Some(rect) = Rect::from_ltrb(x0, y0, x1.max(x0 + 1.0), y1.max(y0 + 1.0)) {
                let path = PathBuilder::from_rect(rect);
                let paint = make_paint(*color);
                let stroke = Stroke {
                    width: *width,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
        Annotation::Blur { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::CapturedMonitor;
    use image::Rgba;

    #[test]
    fn undo_stack_behaves_like_lifo() {
        let mut stack = AnnotationStack::default();
        assert!(stack.is_empty());
        stack.push(Annotation::Line {
            start: (0.0, 0.0),
            end: (10.0, 10.0),
            color: PALETTE[0].rgba,
            width: 3.0,
        });
        assert!(!stack.is_empty());
        assert!(stack.undo());
        assert!(stack.is_empty());
        assert!(!stack.undo());
    }

    #[test]
    fn privacy_blur_softens_sharp_edge_with_linear_pass() {
        let mut img = RgbaImage::from_pixel(40, 40, Rgba([0, 0, 0, 255]));
        for y in 0..40 {
            for x in 20..40 {
                img.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }
        apply_privacy_blur(
            &mut img,
            PixelRect {
                x: 5,
                y: 5,
                w: 30,
                h: 30,
            },
            6,
        );
        let p = img.get_pixel(20, 20)[0];
        assert!(p > 20 && p < 235, "expected blurred mid-tone, got {p}");
        assert_eq!(img.get_pixel(0, 0)[0], 0);
        assert_eq!(img.get_pixel(39, 39)[0], 255);
    }

    #[test]
    fn composite_region_draws_arrow_onto_cropped_output() {
        let px = (20u32 << 16) | (20u32 << 8) | 20u32;
        let cap = VirtualCapture {
            width: 100,
            height: 100,
            monitors: vec![CapturedMonitor {
                screen_x: 0,
                screen_y: 0,
                bounds: PixelRect {
                    x: 0,
                    y: 0,
                    w: 100,
                    h: 100,
                },
                pixels_xrgb: vec![px; 100 * 100],
            }],
        };
        let ann = Annotation::Arrow {
            start: (20.0, 50.0),
            end: (80.0, 50.0),
            color: [239, 68, 68, 255],
            width: 5.0,
        };
        let out = composite_region(
            &cap,
            PixelRect {
                x: 10,
                y: 10,
                w: 80,
                h: 80,
            },
            &[ann],
            None,
        );
        let px = out.get_pixel(40, 40);
        assert!(px[0] > 200 && px[1] < 100, "expected red stroke, got {px:?}");
    }

    #[test]
    fn div_win_matches_exact_integer_division() {
        for &win in &[5u32, 17, 27, 37, 101, 4095] {
            let recip = (1u64 << 32).div_ceil(win as u64);
            for sum in 0..=(255 * win) {
                assert_eq!(
                    div_win(sum, win, recip),
                    (sum / win) as u8,
                    "Mismatch for win={win}, sum={sum}"
                );
            }
        }
    }

    // Deliberately simple reference: four independent passes, no sliding
    // sums, padding shortcuts, reciprocal multiplication or row reuse.
    fn reference_blur(img: &mut RgbaImage, rect: PixelRect, radius: usize) {
        let rect = rect.clamped_to(img.width() as i32, img.height() as i32);
        if rect.w <= 1 || rect.h <= 1 {
            return;
        }
        let r = radius.max(2) as i32;
        for horizontal in [true, false, true, false] {
            let src = img.clone();
            for y in rect.y..rect.bottom() {
                for x in rect.x..rect.right() {
                    let mut sum = [0u32; 3];
                    for i in -r..=r {
                        let (sx, sy) = if horizontal {
                            ((x + i).clamp(rect.x, rect.right() - 1), y)
                        } else {
                            (x, (y + i).clamp(rect.y, rect.bottom() - 1))
                        };
                        let pixel = src.get_pixel(sx as u32, sy as u32);
                        for c in 0..3 {
                            sum[c] += pixel[c] as u32;
                        }
                    }
                    let [red, green, blue] = sum.map(|s| (s / (2 * r + 1) as u32) as u8);
                    img.put_pixel(x as u32, y as u32, Rgba([red, green, blue, 255]));
                }
            }
        }
    }

    #[test]
    fn rolling_blur_matches_reference_including_edges_and_alpha() {
        let mut scratch = BlurScratch::default();
        let src = RgbaImage::from_fn(29, 53, |x, y| {
            Rgba([
                (x * 107 + y * 19) as u8,
                (x * y * 7) as u8,
                (x ^ (y * 47)) as u8,
                (x + y * 11) as u8,
            ])
        });
        for (x, y, w, h, radius) in [
            (0, 0, 29, 53, 0), // minimum radius and repeated wraparound
            (3, 1, 21, 47, 8),
            (-3, -4, 25, 48, 13),
            (2, 8, 40, 58, 18),
            (8, 4, 2, 3, 2),    // radius equal to the last row index
            (4, 5, 3, 2, 2048), // larger than both dimensions, integer division
            (5, 6, 1, 4, 8),
            (0, 0, 2, 1, 8),
            (30, 11, 4, 5, 8),
        ] {
            let rect = PixelRect { x, y, w, h };
            let mut expected = src.clone();
            let mut actual = src.clone();
            reference_blur(&mut expected, rect, radius);
            apply_privacy_blur_with_scratch(&mut actual, rect, radius, &mut scratch);
            assert_eq!(actual, expected, "rect={rect:?}, radius={radius}");
        }
    }

    #[test]
    fn blur_scratch_is_window_bounded_and_releasable() {
        let mut scratch = BlurScratch::default();
        let mut img = RgbaImage::from_pixel(32, 32, Rgba([10, 20, 30, 255]));
        apply_privacy_blur_with_scratch(
            &mut img,
            PixelRect { x: 0, y: 0, w: 32, h: 32 },
            4,
            &mut scratch,
        );
        assert_eq!(scratch.rows.len(), 32 * (2 * 4 + 2));
        assert_eq!(scratch.sums.len(), 32);
        scratch.release();
        assert_eq!(scratch.rows.capacity(), 0);
        assert_eq!(scratch.sums.capacity(), 0);
    }
}

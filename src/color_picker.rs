use tiny_skia::{
    FillRule, LineCap, LineJoin, PathBuilder, Pixmap, PixmapPaint, PremultipliedColorU8, Stroke,
    Transform,
};

use crate::config::{UiFont, format_hex_rgb};
use crate::tools::PixelRect;
use crate::ui::{
    draw_rounded_rect, draw_text, measure_text, paint_rgba, stroke_rounded_rect,
};

pub const PICKER_W: i32 = 244;
pub const PICKER_H: i32 = 198;

const SV_RECT: PixelRect = PixelRect {
    x: 12,
    y: 12,
    w: 192,
    h: 136,
};
const HUE_RECT: PixelRect = PixelRect {
    x: 214,
    y: 12,
    w: 18,
    h: 136,
};
const EYEDROPPER_RECT: PixelRect = PixelRect {
    x: 168,
    y: 158,
    w: 28,
    h: 28,
};
const OVERLAY_DONE_RECT: PixelRect = PixelRect {
    x: 202,
    y: 158,
    w: 30,
    h: 28,
};
const SETTINGS_DONE_RECT: PixelRect = PixelRect {
    x: 172,
    y: 158,
    w: 60,
    h: 28,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickerDrag {
    None,
    Sv,
    Hue,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickerHover {
    None,
    Sv,
    Hue,
    Eyedropper,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickerClick {
    Outside,
    Inside,
    ColorChanged([u8; 3]),
    Eyedropper,
    Done,
}

/// Converts `(hue [0..360), sat [0..1], val [0..1])` into `[r, g, b]`.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);

    let c = v * s;
    let h_prime = h / 60.0;
    let x = c * (1.0 - (h_prime % 2.0 - 1.0).abs());
    let m = v - c;

    let (r1, g1, b1) = if h_prime < 1.0 {
        (c, x, 0.0)
    } else if h_prime < 2.0 {
        (x, c, 0.0)
    } else if h_prime < 3.0 {
        (0.0, c, x)
    } else if h_prime < 4.0 {
        (0.0, x, c)
    } else if h_prime < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };

    [
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

/// Converts `[r, g, b]` into `(hue [0..360), sat [0..1], val [0..1])`.
pub fn rgb_to_hsv(rgb: [u8; 3]) -> (f32, f32, f32) {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta <= 1e-6 {
        0.0
    } else if (max - r).abs() <= 1e-6 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= 1e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };

    let s = if max <= 1e-6 { 0.0 } else { delta / max };
    (h.rem_euclid(360.0), s, max)
}

pub struct ColorPickerState {
    pub hue: f32,
    pub sat: f32,
    pub val: f32,
    pub drag: PickerDrag,
    cached_hue_bits: u32,
    sv_pixmap: Option<Pixmap>,
    hue_pixmap: Option<Pixmap>,
}

impl ColorPickerState {
    pub fn from_rgb(rgb: [u8; 3]) -> Self {
        let (hue, sat, val) = rgb_to_hsv(rgb);
        Self {
            hue,
            sat,
            val,
            drag: PickerDrag::None,
            cached_hue_bits: u32::MAX,
            sv_pixmap: None,
            hue_pixmap: None,
        }
    }

    pub fn sync_from_rgb(&mut self, rgb: [u8; 3]) {
        if self.current_rgb() == rgb {
            return;
        }
        let (h, s, v) = rgb_to_hsv(rgb);
        if s > 0.001 {
            self.hue = h;
        }
        self.sat = s;
        self.val = v;
    }

    pub fn current_rgb(&self) -> [u8; 3] {
        hsv_to_rgb(self.hue, self.sat, self.val)
    }

    pub fn hover_at(lx: i32, ly: i32, show_eyedropper: bool) -> PickerHover {
        if SV_RECT.contains(lx, ly) {
            PickerHover::Sv
        } else if HUE_RECT.contains(lx, ly) {
            PickerHover::Hue
        } else if show_eyedropper && EYEDROPPER_RECT.contains(lx, ly) {
            PickerHover::Eyedropper
        } else if (show_eyedropper && OVERLAY_DONE_RECT.contains(lx, ly))
            || (!show_eyedropper && SETTINGS_DONE_RECT.contains(lx, ly))
        {
            PickerHover::Done
        } else {
            PickerHover::None
        }
    }

    pub fn handle_press(&mut self, lx: i32, ly: i32, show_eyedropper: bool) -> PickerClick {
        if !(0..PICKER_W).contains(&lx) || !(0..PICKER_H).contains(&ly) {
            return PickerClick::Outside;
        }
        if SV_RECT.contains(lx, ly) {
            self.drag = PickerDrag::Sv;
            self.set_sv_from_local(lx, ly);
            return PickerClick::ColorChanged(self.current_rgb());
        }
        if HUE_RECT.contains(lx, ly) {
            self.drag = PickerDrag::Hue;
            self.set_hue_from_local(ly);
            return PickerClick::ColorChanged(self.current_rgb());
        }
        if show_eyedropper && EYEDROPPER_RECT.contains(lx, ly) {
            return PickerClick::Eyedropper;
        }
        if (show_eyedropper && OVERLAY_DONE_RECT.contains(lx, ly))
            || (!show_eyedropper && SETTINGS_DONE_RECT.contains(lx, ly))
        {
            return PickerClick::Done;
        }
        PickerClick::Inside
    }

    pub fn handle_move(&mut self, lx: i32, ly: i32) -> Option<[u8; 3]> {
        match self.drag {
            PickerDrag::None => None,
            PickerDrag::Sv => {
                self.set_sv_from_local(lx, ly);
                Some(self.current_rgb())
            }
            PickerDrag::Hue => {
                self.set_hue_from_local(ly);
                Some(self.current_rgb())
            }
        }
    }

    pub fn handle_release(&mut self) -> bool {
        if self.drag != PickerDrag::None {
            self.drag = PickerDrag::None;
            true
        } else {
            false
        }
    }

    fn set_sv_from_local(&mut self, lx: i32, ly: i32) {
        let sx = (lx - SV_RECT.x).clamp(0, SV_RECT.w - 1) as f32;
        let sy = (ly - SV_RECT.y).clamp(0, SV_RECT.h - 1) as f32;
        self.sat = (sx / (SV_RECT.w - 1) as f32).clamp(0.0, 1.0);
        self.val = (1.0 - sy / (SV_RECT.h - 1) as f32).clamp(0.0, 1.0);
    }

    fn set_hue_from_local(&mut self, ly: i32) {
        let hy = (ly - HUE_RECT.y).clamp(0, HUE_RECT.h - 1) as f32;
        self.hue = ((hy / (HUE_RECT.h - 1) as f32) * 359.9).clamp(0.0, 359.9);
    }

    fn ensure_sv_pixmap(&mut self) -> &Pixmap {
        let hue_bits = (self.hue * 10.0).round() as u32;
        if self.sv_pixmap.is_none() || self.cached_hue_bits != hue_bits {
            let w = SV_RECT.w as u32;
            let h = SV_RECT.h as u32;
            let pix = self
                .sv_pixmap
                .get_or_insert_with(|| Pixmap::new(w, h).unwrap());
            let pixels = pix.pixels_mut();
            let hue_rgb = hsv_to_rgb(self.hue, 1.0, 1.0);
            let hr = hue_rgb[0] as f32;
            let hg = hue_rgb[1] as f32;
            let hb = hue_rgb[2] as f32;

            for y in 0..SV_RECT.h {
                let v = 1.0 - y as f32 / (SV_RECT.h - 1) as f32;
                let row_off = y as usize * SV_RECT.w as usize;
                for x in 0..SV_RECT.w {
                    let s = x as f32 / (SV_RECT.w - 1) as f32;
                    let r = ((255.0 + (hr - 255.0) * s) * v).round() as u8;
                    let g = ((255.0 + (hg - 255.0) * s) * v).round() as u8;
                    let b = ((255.0 + (hb - 255.0) * s) * v).round() as u8;
                    pixels[row_off + x as usize] = PremultipliedColorU8::from_rgba(r, g, b, 255)
                        .unwrap();
                }
            }
            self.cached_hue_bits = hue_bits;
        }
        self.sv_pixmap.as_ref().unwrap()
    }

    fn ensure_hue_pixmap(&mut self) -> &Pixmap {
        if self.hue_pixmap.is_none() {
            let w = HUE_RECT.w as u32;
            let h = HUE_RECT.h as u32;
            let mut pix = Pixmap::new(w, h).unwrap();
            let pixels = pix.pixels_mut();
            for y in 0..HUE_RECT.h {
                let hue = (y as f32 / (HUE_RECT.h - 1) as f32) * 360.0;
                let rgb = hsv_to_rgb(hue, 1.0, 1.0);
                let pm = PremultipliedColorU8::from_rgba(rgb[0], rgb[1], rgb[2], 255).unwrap();
                let row_off = y as usize * HUE_RECT.w as usize;
                pixels[row_off..row_off + HUE_RECT.w as usize].fill(pm);
            }
            self.hue_pixmap = Some(pix);
        }
        self.hue_pixmap.as_ref().unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_into(
        &mut self,
        pix: &mut Pixmap,
        origin_x: i32,
        origin_y: i32,
        font: UiFont,
        border_rgb: [u8; 3],
        hover: PickerHover,
        show_eyedropper: bool,
    ) {
        let ox = origin_x as f32;
        let oy = origin_y as f32;

        // Card background + themed border
        draw_rounded_rect(
            pix,
            ox + 0.5,
            oy + 0.5,
            PICKER_W as f32 - 1.0,
            PICKER_H as f32 - 1.0,
            10.0,
            [24, 27, 34, 248],
        );
        stroke_rounded_rect(
            pix,
            ox + 0.5,
            oy + 0.5,
            PICKER_W as f32 - 1.0,
            PICKER_H as f32 - 1.0,
            10.0,
            [border_rgb[0], border_rgb[1], border_rgb[2], 210],
            1.0,
        );

        let paint = PixmapPaint::default();
        let sv_pix = self.ensure_sv_pixmap().as_ref();
        pix.draw_pixmap(
            origin_x + SV_RECT.x,
            origin_y + SV_RECT.y,
            sv_pix,
            &paint,
            Transform::identity(),
            None,
        );
        stroke_rounded_rect(
            pix,
            (origin_x + SV_RECT.x) as f32 - 0.5,
            (origin_y + SV_RECT.y) as f32 - 0.5,
            SV_RECT.w as f32 + 1.0,
            SV_RECT.h as f32 + 1.0,
            2.0,
            [71, 85, 105, 220],
            1.0,
        );

        let hue_pix = self.ensure_hue_pixmap().as_ref();
        pix.draw_pixmap(
            origin_x + HUE_RECT.x,
            origin_y + HUE_RECT.y,
            hue_pix,
            &paint,
            Transform::identity(),
            None,
        );
        stroke_rounded_rect(
            pix,
            (origin_x + HUE_RECT.x) as f32 - 0.5,
            (origin_y + HUE_RECT.y) as f32 - 0.5,
            HUE_RECT.w as f32 + 1.0,
            HUE_RECT.h as f32 + 1.0,
            2.0,
            [71, 85, 105, 220],
            1.0,
        );

        // SV reticle
        let rx = (origin_x + SV_RECT.x) as f32 + self.sat * (SV_RECT.w - 1) as f32;
        let ry = (origin_y + SV_RECT.y) as f32 + (1.0 - self.val) * (SV_RECT.h - 1) as f32;
        if let Some(outer) = PathBuilder::from_circle(rx, ry, 5.5) {
            let stroke = Stroke {
                width: 2.0,
                ..Stroke::default()
            };
            pix.stroke_path(
                &outer,
                &paint_rgba([15, 23, 42, 230]),
                &stroke,
                Transform::identity(),
                None,
            );
        }
        if let Some(inner) = PathBuilder::from_circle(rx, ry, 4.3) {
            let stroke = Stroke {
                width: 1.5,
                ..Stroke::default()
            };
            pix.stroke_path(
                &inner,
                &paint_rgba([255, 255, 255, 255]),
                &stroke,
                Transform::identity(),
                None,
            );
        }

        // Hue thumb indicator
        let hy = (origin_y + HUE_RECT.y) as f32 + (self.hue / 360.0) * (HUE_RECT.h - 1) as f32;
        draw_rounded_rect(
            pix,
            (origin_x + HUE_RECT.x - 2) as f32,
            hy - 3.0,
            (HUE_RECT.w + 4) as f32,
            6.0,
            2.5,
            [255, 255, 255, 245],
        );
        stroke_rounded_rect(
            pix,
            (origin_x + HUE_RECT.x - 2) as f32,
            hy - 3.0,
            (HUE_RECT.w + 4) as f32,
            6.0,
            2.5,
            [15, 23, 42, 235],
            1.0,
        );

        // Footer: preview swatch + hex readout + actions
        let rgb = self.current_rgb();
        draw_rounded_rect(
            pix,
            (origin_x + 12) as f32,
            (origin_y + 160) as f32,
            24.0,
            24.0,
            5.0,
            [rgb[0], rgb[1], rgb[2], 255],
        );
        stroke_rounded_rect(
            pix,
            (origin_x + 12) as f32,
            (origin_y + 160) as f32,
            24.0,
            24.0,
            5.0,
            [100, 116, 139, 220],
            1.0,
        );

        let hex_str = format_hex_rgb(rgb);
        let (_, hex_th) = measure_text(font, &hex_str, 2);
        draw_text(
            pix,
            font,
            &hex_str,
            origin_x + 44,
            origin_y + 158 + (28 - hex_th) / 2,
            2,
            [226, 232, 240, 255],
        );

        if show_eyedropper {
            let eye_bg = if hover == PickerHover::Eyedropper {
                [55, 65, 81, 245]
            } else {
                [38, 42, 51, 245]
            };
            draw_rounded_rect(
                pix,
                (origin_x + EYEDROPPER_RECT.x) as f32,
                (origin_y + EYEDROPPER_RECT.y) as f32,
                EYEDROPPER_RECT.w as f32,
                EYEDROPPER_RECT.h as f32,
                6.0,
                eye_bg,
            );
            stroke_rounded_rect(
                pix,
                (origin_x + EYEDROPPER_RECT.x) as f32 + 0.5,
                (origin_y + EYEDROPPER_RECT.y) as f32 + 0.5,
                EYEDROPPER_RECT.w as f32 - 1.0,
                EYEDROPPER_RECT.h as f32 - 1.0,
                6.0,
                [71, 85, 105, 220],
                1.0,
            );
            draw_eyedropper_icon(
                pix,
                origin_x + EYEDROPPER_RECT.x,
                origin_y + EYEDROPPER_RECT.y,
                EYEDROPPER_RECT.w,
                EYEDROPPER_RECT.h,
                [248, 250, 252, 255],
            );

            let done_bg = if hover == PickerHover::Done {
                [59, 130, 246, 255]
            } else {
                [37, 99, 235, 245]
            };
            draw_rounded_rect(
                pix,
                (origin_x + OVERLAY_DONE_RECT.x) as f32,
                (origin_y + OVERLAY_DONE_RECT.y) as f32,
                OVERLAY_DONE_RECT.w as f32,
                OVERLAY_DONE_RECT.h as f32,
                6.0,
                done_bg,
            );
            draw_check_icon(
                pix,
                origin_x + OVERLAY_DONE_RECT.x,
                origin_y + OVERLAY_DONE_RECT.y,
                OVERLAY_DONE_RECT.w,
                OVERLAY_DONE_RECT.h,
                [255, 255, 255, 255],
            );
        } else {
            let done_bg = if hover == PickerHover::Done {
                [59, 130, 246, 255]
            } else {
                [37, 99, 235, 245]
            };
            draw_rounded_rect(
                pix,
                (origin_x + SETTINGS_DONE_RECT.x) as f32,
                (origin_y + SETTINGS_DONE_RECT.y) as f32,
                SETTINGS_DONE_RECT.w as f32,
                SETTINGS_DONE_RECT.h as f32,
                6.0,
                done_bg,
            );
            let (dw, dh) = measure_text(font, "Done", 2);
            draw_text(
                pix,
                font,
                "Done",
                origin_x + SETTINGS_DONE_RECT.x + (SETTINGS_DONE_RECT.w - dw) / 2,
                origin_y + SETTINGS_DONE_RECT.y + (SETTINGS_DONE_RECT.h - dh) / 2,
                2,
                [255, 255, 255, 255],
            );
        }
    }
}

/// Draws a crisp anti-aliased rainbow spectrum ring button with an active colour center dot.
#[allow(clippy::too_many_arguments)]
pub fn draw_color_picker_button(
    pix: &mut Pixmap,
    cx: f32,
    cy: f32,
    outer_r: f32,
    active_rgb: [u8; 3],
    gap_bg: [u8; 4],
    selected: bool,
    hovered: bool,
) {
    if selected {
        if let Some(ring) = PathBuilder::from_circle(cx, cy, outer_r + 2.6) {
            pix.fill_path(
                &ring,
                &paint_rgba([255, 255, 255, 255]),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        if let Some(gap) = PathBuilder::from_circle(cx, cy, outer_r + 0.9) {
            pix.fill_path(
                &gap,
                &paint_rgba(gap_bg),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    } else if hovered
        && let Some(ring) = PathBuilder::from_circle(cx, cy, outer_r + 1.9)
    {
        pix.fill_path(
            &ring,
            &paint_rgba([161, 161, 170, 220]),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    let inner_r = outer_r * 0.54;
    let pw = pix.width() as i32;
    let ph = pix.height() as i32;
    let x0 = (cx - outer_r - 1.0).floor().max(0.0) as i32;
    let y0 = (cy - outer_r - 1.0).floor().max(0.0) as i32;
    let x1 = (cx + outer_r + 1.0).ceil().min((pw - 1) as f32) as i32;
    let y1 = (cy + outer_r + 1.0).ceil().min((ph - 1) as f32) as i32;
    let stride = pw as usize;
    let pixels = pix.pixels_mut();

    for py in y0..=y1 {
        let dy = py as f32 + 0.5 - cy;
        for px in x0..=x1 {
            let dx = px as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let outer_cov = (outer_r + 0.5 - dist).clamp(0.0, 1.0);
            let inner_cov = (dist - (inner_r - 0.5)).clamp(0.0, 1.0);
            let cov = outer_cov.min(inner_cov);
            if cov <= 0.0 {
                continue;
            }
            let angle = dy.atan2(dx).to_degrees().rem_euclid(360.0);
            let rgb = hsv_to_rgb(angle, 1.0, 1.0);
            let a = (cov * 255.0).round() as u32;
            let sr = (rgb[0] as u32 * a + 127) / 255;
            let sg = (rgb[1] as u32 * a + 127) / 255;
            let sb = (rgb[2] as u32 * a + 127) / 255;
            let idx = py as usize * stride + px as usize;
            let dst = pixels[idx];
            if a >= 255 {
                pixels[idx] =
                    PremultipliedColorU8::from_rgba(sr as u8, sg as u8, sb as u8, 255).unwrap();
            } else {
                let inv_a = 255 - a;
                let dr = sr + ((dst.red() as u32 * inv_a + 127) / 255);
                let dg = sg + ((dst.green() as u32 * inv_a + 127) / 255);
                let db = sb + ((dst.blue() as u32 * inv_a + 127) / 255);
                let da = a + ((dst.alpha() as u32 * inv_a + 127) / 255);
                pixels[idx] = PremultipliedColorU8::from_rgba(
                    dr.min(da) as u8,
                    dg.min(da) as u8,
                    db.min(da) as u8,
                    da.min(255) as u8,
                )
                .unwrap_or(dst);
            }
        }
    }

    if let Some(dot) = PathBuilder::from_circle(cx, cy, outer_r * 0.38) {
        pix.fill_path(
            &dot,
            &paint_rgba([active_rgb[0], active_rgb[1], active_rgb[2], 255]),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn draw_eyedropper_icon(pix: &mut Pixmap, x: i32, y: i32, w: i32, h: i32, col: [u8; 4]) {
    let cx = x as f32 + w as f32 * 0.5;
    let cy = y as f32 + h as f32 * 0.5;
    let stroke = Stroke {
        width: 1.8,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };

    // Pipette body & tip
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.5, cy + 5.5);
    pb.line_to(cx - 4.0, cy + 1.5);
    pb.line_to(cx + 2.5, cy - 5.0);
    pb.line_to(cx + 5.0, cy - 2.5);
    pb.line_to(cx - 1.5, cy + 4.0);
    pb.close();
    if let Some(path) = pb.finish() {
        pix.stroke_path(&path, &paint_rgba(col), &stroke, Transform::identity(), None);
    }

    // Crossbar & bulb cap
    let mut cap = PathBuilder::new();
    cap.move_to(cx + 0.5, cy - 6.0);
    cap.line_to(cx + 6.0, cy - 0.5);
    cap.move_to(cx + 3.5, cy - 4.0);
    cap.line_to(cx + 5.5, cy - 6.0);
    if let Some(path) = cap.finish() {
        pix.stroke_path(&path, &paint_rgba(col), &stroke, Transform::identity(), None);
    }
}

fn draw_check_icon(pix: &mut Pixmap, x: i32, y: i32, w: i32, h: i32, col: [u8; 4]) {
    let cx = x as f32 + w as f32 * 0.5;
    let cy = y as f32 + h as f32 * 0.5;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.5, cy + 0.5);
    pb.line_to(cx - 1.5, cy + 4.5);
    pb.line_to(cx + 6.0, cy - 4.0);
    if let Some(path) = pb.finish() {
        let stroke = Stroke {
            width: 2.2,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pix.stroke_path(&path, &paint_rgba(col), &stroke, Transform::identity(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_rgb_roundtrips_primaries_and_samples() {
        let samples = [
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [255, 24, 36],
            [255, 0, 85],
            [56, 189, 248],
            [255, 255, 255],
            [0, 0, 0],
            [128, 128, 128],
        ];
        for rgb in samples {
            let (h, s, v) = rgb_to_hsv(rgb);
            let out = hsv_to_rgb(h, s, v);
            for c in 0..3 {
                assert!(
                    (rgb[c] as i16 - out[c] as i16).abs() <= 1,
                    "mismatch for {rgb:?}: hsv=({h},{s},{v}) -> {out:?}"
                );
            }
        }
    }

    #[test]
    fn picker_hex_fits_across_all_fonts() {
        for &font in &UiFont::ALL {
            let (w, _) = measure_text(font, "#FFFFFF", 2);
            assert!(w <= 122, "{font:?} hex readout too wide for picker footer: {w}");
        }
    }

    #[test]
    fn picker_drag_updates_sv_and_hue() {
        let mut picker = ColorPickerState::from_rgb([255, 24, 36]);
        assert_eq!(picker.handle_press(-1, 10, true), PickerClick::Outside);

        let res = picker.handle_press(SV_RECT.x + SV_RECT.w - 1, SV_RECT.y, true);
        assert!(matches!(res, PickerClick::ColorChanged(_)));
        assert_eq!(picker.drag, PickerDrag::Sv);

        // Top-left of SV square is pure white regardless of hue
        let white = picker.handle_move(SV_RECT.x, SV_RECT.y).unwrap();
        assert_eq!(white, [255, 255, 255]);
        assert!(picker.handle_release());
        assert_eq!(picker.drag, PickerDrag::None);

        // Hue drag near ~1/3 of bar should yield green-ish hue (~120 deg)
        let _ = picker.handle_press(HUE_RECT.x + 2, HUE_RECT.y + HUE_RECT.h / 3, false);
        assert_eq!(picker.drag, PickerDrag::Hue);
        assert!((picker.hue - 120.0).abs() < 10.0);
        assert!(picker.handle_release());
    }
}

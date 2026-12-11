use tiny_skia::{
    Color, FillRule, Paint, PathBuilder, Pixmap, PremultipliedColorU8, Rect, Stroke, Transform,
};

use crate::config::UiFont;

pub fn paint_rgba(c: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(c[0], c[1], c[2], c[3]));
    p.anti_alias = true;
    p
}

pub fn fill_solid_rect(pix: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, col: [u8; 4]) {
    if let Some(rect) = Rect::from_xywh(x, y, w, h) {
        pix.fill_rect(rect, &paint_rgba(col), Transform::identity(), None);
    }
}

pub fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w * 0.5).min(h * 0.5);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn draw_rounded_rect(pix: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, col: [u8; 4]) {
    if let Some(path) = rounded_rect_path(x, y, w, h, r) {
        pix.fill_path(&path, &paint_rgba(col), FillRule::Winding, Transform::identity(), None);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn stroke_rounded_rect(
    pix: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    col: [u8; 4],
    width: f32,
) {
    if let Some(path) = rounded_rect_path(x, y, w, h, r) {
        let stroke = Stroke {
            width,
            ..Stroke::default()
        };
        pix.stroke_path(&path, &paint_rgba(col), &stroke, Transform::identity(), None);
    }
}

/// Alpha-composites a premultiplied `tiny-skia::Pixmap` onto a `softbuffer` `0x00RRGGBB` buffer.
pub fn blit_pixmap(buf: &mut [u32], buf_w: i32, buf_h: i32, pix: &Pixmap, dst_x: i32, dst_y: i32) {
    blit_pixmap_clipped(buf, buf_w, buf_h, pix, dst_x, dst_y, 0, 0, buf_w, buf_h);
}

/// Alpha-composites `pix` at `(dst_x, dst_y)` clipped to `[clip_x0..clip_x1, clip_y0..clip_y1)`.
#[allow(clippy::too_many_arguments)]
pub fn blit_pixmap_clipped(
    buf: &mut [u32],
    buf_w: i32,
    buf_h: i32,
    pix: &Pixmap,
    dst_x: i32,
    dst_y: i32,
    clip_x0: i32,
    clip_y0: i32,
    clip_x1: i32,
    clip_y1: i32,
) {
    let pw = pix.width() as i32;
    let ph = pix.height() as i32;
    let data = pix.data();

    let min_x = dst_x.max(clip_x0).max(0);
    let max_x = (dst_x + pw).min(clip_x1).min(buf_w);
    let min_y = dst_y.max(clip_y0).max(0);
    let max_y = (dst_y + ph).min(clip_y1).min(buf_h);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let stride = buf_w as usize;
    let pw_u = pw as usize;
    let (data_px, _) = data.as_chunks::<4>();
    let span = (max_x - min_x) as usize;
    let src_x_off = (min_x - dst_x) as usize;
    let dst_x_off = min_x as usize;

    for ty in min_y..max_y {
        let py = (ty - dst_y) as usize;
        let src_row = &data_px[py * pw_u + src_x_off..][..span];
        let dst_row = &mut buf[ty as usize * stride + dst_x_off..][..span];

        for (&sp, d) in src_row.iter().zip(dst_row.iter_mut()) {
            let a = sp[3] as u32;
            if a == 0 {
                continue;
            }
            let sr = sp[0] as u32;
            let sg = sp[1] as u32;
            let sb = sp[2] as u32;

            if a == 255 {
                *d = (sr << 16) | (sg << 8) | sb;
            } else {
                let inv_a = 255 - a;
                let prev = *d;
                let dr = (prev >> 16) & 0xFF;
                let dg = (prev >> 8) & 0xFF;
                let db = prev & 0xFF;
                let out_r = (sr + ((dr * inv_a) >> 8)).min(255);
                let out_g = (sg + ((dg * inv_a) >> 8)).min(255);
                let out_b = (sb + ((db * inv_a) >> 8)).min(255);
                *d = (out_r << 16) | (out_g << 8) | out_b;
            }
        }
    }
}

#[inline]
fn div255_tiny_skia(x: u32) -> u8 {
    ((x + 255) >> 8) as u8
}

/// Crisp 5x7 bitmap font renderer with zero external font files or shaping overhead.
pub fn draw_bitmap_text(
    pix: &mut Pixmap,
    text: &str,
    start_x: i32,
    start_y: i32,
    scale: i32,
    col: [u8; 4],
) {
    if scale <= 0 || col[3] == 0 {
        return;
    }
    let pw = pix.width() as i32;
    let ph = pix.height() as i32;
    let stride = pw as usize;
    let pixels = pix.pixels_mut();
    let src_pm = Color::from_rgba8(col[0], col[1], col[2], col[3])
        .premultiply()
        .to_color_u8();
    let opaque = col[3] == 255;
    let inv_a = (255 - src_pm.alpha()) as u32;

    for (idx, ch) in text.chars().enumerate() {
        let glyph = glyph_5x7(ch);
        let gx = start_x + idx as i32 * 6 * scale;
        if gx >= pw || gx + 5 * scale <= 0 {
            continue;
        }
        for (row, &bits) in glyph.iter().enumerate() {
            if bits == 0 {
                continue;
            }
            let y0 = (start_y + row as i32 * scale).max(0);
            let y1 = (start_y + (row as i32 + 1) * scale).min(ph);
            if y0 >= y1 {
                continue;
            }
            for bit in 0..5 {
                if (bits >> (4 - bit)) & 1 == 1 {
                    let x0 = (gx + bit * scale).max(0);
                    let x1 = (gx + (bit + 1) * scale).min(pw);
                    if x0 >= x1 {
                        continue;
                    }
                    let ux0 = x0 as usize;
                    let ux1 = x1 as usize;
                    for py in y0 as usize..y1 as usize {
                        let dst_row = &mut pixels[py * stride + ux0..py * stride + ux1];
                        if opaque {
                            dst_row.fill(src_pm);
                        } else {
                            for d in dst_row.iter_mut() {
                                let r = src_pm.red() + div255_tiny_skia(d.red() as u32 * inv_a);
                                let g = src_pm.green() + div255_tiny_skia(d.green() as u32 * inv_a);
                                let b = src_pm.blue() + div255_tiny_skia(d.blue() as u32 * inv_a);
                                let a = src_pm.alpha() + div255_tiny_skia(d.alpha() as u32 * inv_a);
                                *d = PremultipliedColorU8::from_rgba(r, g, b, a)
                                    .unwrap_or(src_pm);
                            }
                        }
                    }
                }
            }
        }
    }
}

pub fn text_pixel_width(text: &str, scale: i32) -> i32 {
    if text.is_empty() {
        0
    } else {
        (text.chars().count() as i32 * 6 - 1) * scale
    }
}

/// Measures `(width, height)` in logical pixels for `text` rendered with `font` at `scale`.
pub fn measure_text(font: UiFont, text: &str, scale: i32) -> (i32, i32) {
    if text.is_empty() || scale <= 0 {
        return (0, 0);
    }
    #[cfg(target_os = "windows")]
    if let Some(face) = font.win32_face()
        && let Some(dims) = gdi_text::measure_gdi(face, text, scale)
    {
        return dims;
    }
    #[cfg(not(target_os = "windows"))]
    let _ = font;
    (text_pixel_width(text, scale), 7 * scale)
}

/// Draws `text` onto `pix` using the selected `UiFont` at logical `scale`.
pub fn draw_text(
    pix: &mut Pixmap,
    font: UiFont,
    text: &str,
    start_x: i32,
    start_y: i32,
    scale: i32,
    col: [u8; 4],
) {
    if text.is_empty() || scale <= 0 || col[3] == 0 {
        return;
    }
    #[cfg(target_os = "windows")]
    if let Some(face) = font.win32_face()
        && gdi_text::draw_gdi(pix, face, text, start_x, start_y, scale, col)
    {
        return;
    }
    #[cfg(not(target_os = "windows"))]
    let _ = font;
    draw_bitmap_text(pix, text, start_x, start_y, scale, col);
}

#[cfg(target_os = "windows")]
mod gdi_text {
    use std::ffi::OsStr;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    use tiny_skia::{Pixmap, PremultipliedColorU8};

    use super::div255_tiny_skia;

    const DEFAULT_CHARSET: u32 = 1;
    const OUT_TT_PRECIS: u32 = 4;
    const CLIP_DEFAULT_PRECIS: u32 = 0;
    const ANTIALIASED_QUALITY: u32 = 4;
    const DEFAULT_PITCH: u32 = 0;
    const TRANSPARENT: i32 = 1;
    const DIB_RGB_COLORS: u32 = 0;
    const BI_RGB: u32 = 0;

    #[allow(clippy::upper_case_acronyms)]
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct SIZE {
        cx: i32,
        cy: i32,
    }

    #[allow(clippy::upper_case_acronyms)]
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct BITMAPINFOHEADER {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[allow(clippy::upper_case_acronyms)]
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct BITMAPINFO {
        bmi_header: BITMAPINFOHEADER,
        bmi_colors: [u32; 1],
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(hdc: isize) -> isize;
        fn DeleteDC(hdc: isize) -> i32;
        fn CreateFontW(
            c_height: i32,
            c_width: i32,
            c_escapement: i32,
            c_orientation: i32,
            c_weight: i32,
            b_italic: u32,
            b_underline: u32,
            b_strike_out: u32,
            i_char_set: u32,
            i_out_precision: u32,
            i_clip_precision: u32,
            i_quality: u32,
            i_pitch_and_family: u32,
            psz_face_name: *const u16,
        ) -> isize;
        fn SelectObject(hdc: isize, h: isize) -> isize;
        fn DeleteObject(ho: isize) -> i32;
        fn CreateDIBSection(
            hdc: isize,
            lpbmi: *const BITMAPINFO,
            usage: u32,
            ppv_bits: *mut *mut u8,
            h_section: isize,
            offset: u32,
        ) -> isize;
        fn GetTextExtentPoint32W(
            hdc: isize,
            lp_string: *const u16,
            c: i32,
            psizl: *mut SIZE,
        ) -> i32;
        fn SetBkMode(hdc: isize, mode: i32) -> i32;
        fn SetTextColor(hdc: isize, color: u32) -> u32;
        fn ExtTextOutW(
            hdc: isize,
            x: i32,
            y: i32,
            options: u32,
            lprect: *const u8,
            lp_string: *const u16,
            c: u32,
            lp_dx: *const i32,
        ) -> i32;
        fn GdiFlush() -> i32;
    }

    fn gdi_font_params(scale: i32) -> (i32, i32) {
        let height = if scale <= 1 {
            -12
        } else if scale == 2 {
            -15
        } else {
            -(7 * scale + 2)
        };
        (height, 400)
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn create_gdi_font(face: &str, scale: i32) -> isize {
        let (height, weight) = gdi_font_params(scale);
        let face_w = to_wide_null(face);
        unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_TT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                DEFAULT_PITCH,
                face_w.as_ptr(),
            )
        }
    }

    pub fn measure_gdi(face: &str, text: &str, scale: i32) -> Option<(i32, i32)> {
        let hdc = unsafe { CreateCompatibleDC(0) };
        if hdc == 0 {
            return None;
        }
        let hfont = create_gdi_font(face, scale);
        if hfont == 0 {
            unsafe { DeleteDC(hdc) };
            return None;
        }
        let old_font = unsafe { SelectObject(hdc, hfont) };
        let wide: Vec<u16> = OsStr::new(text).encode_wide().collect();
        let mut sz = SIZE::default();
        let ok = if wide.is_empty() {
            1
        } else {
            unsafe { GetTextExtentPoint32W(hdc, wide.as_ptr(), wide.len() as i32, &mut sz) }
        };
        unsafe {
            SelectObject(hdc, old_font);
            DeleteObject(hfont);
            DeleteDC(hdc);
        }
        if ok != 0 && sz.cx > 0 && sz.cy > 0 {
            Some((sz.cx, sz.cy))
        } else {
            None
        }
    }

    pub fn draw_gdi(
        pix: &mut Pixmap,
        face: &str,
        text: &str,
        start_x: i32,
        start_y: i32,
        scale: i32,
        col: [u8; 4],
    ) -> bool {
        let hdc = unsafe { CreateCompatibleDC(0) };
        if hdc == 0 {
            return false;
        }
        let hfont = create_gdi_font(face, scale);
        if hfont == 0 {
            unsafe { DeleteDC(hdc) };
            return false;
        }
        let old_font = unsafe { SelectObject(hdc, hfont) };
        let wide: Vec<u16> = OsStr::new(text).encode_wide().collect();
        let mut sz = SIZE::default();
        let ext_ok = unsafe {
            GetTextExtentPoint32W(hdc, wide.as_ptr(), wide.len() as i32, &mut sz)
        };
        if ext_ok == 0 || sz.cx <= 0 || sz.cy <= 0 {
            unsafe {
                SelectObject(hdc, old_font);
                DeleteObject(hfont);
                DeleteDC(hdc);
            }
            return false;
        }

        let dib_w = sz.cx + 2;
        let dib_h = sz.cy;
        let mut bmi: BITMAPINFO = unsafe { zeroed() };
        bmi.bmi_header.bi_size = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmi_header.bi_width = dib_w;
        bmi.bmi_header.bi_height = -dib_h;
        bmi.bmi_header.bi_planes = 1;
        bmi.bmi_header.bi_bit_count = 32;
        bmi.bmi_header.bi_compression = BI_RGB;

        let mut bits_ptr: *mut u8 = null_mut();
        let hbm = unsafe { CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, 0, 0) };
        if hbm == 0 || bits_ptr.is_null() {
            if hbm != 0 {
                unsafe { DeleteObject(hbm) };
            }
            unsafe {
                SelectObject(hdc, old_font);
                DeleteObject(hfont);
                DeleteDC(hdc);
            }
            return false;
        }

        let total_bytes = (dib_w as usize) * (dib_h as usize) * 4;
        unsafe {
            std::ptr::write_bytes(bits_ptr, 0, total_bytes);
        }

        let old_bmp = unsafe { SelectObject(hdc, hbm) };
        unsafe {
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, 0x00FF_FFFF);
            ExtTextOutW(
                hdc,
                0,
                0,
                0,
                null(),
                wide.as_ptr(),
                wide.len() as u32,
                null(),
            );
            GdiFlush();
        }

        let dib_slice = unsafe { std::slice::from_raw_parts(bits_ptr, total_bytes) };
        let pw = pix.width() as i32;
        let ph = pix.height() as i32;
        let stride = pw as usize;
        let pixels = pix.pixels_mut();

        let y0 = start_y.max(0);
        let y1 = (start_y + dib_h).min(ph);
        let x0 = start_x.max(0);
        let x1 = (start_x + dib_w).min(pw);

        if x0 < x1 && y0 < y1 {
            let alpha_u = col[3] as u32;
            let r_u = col[0] as u32;
            let g_u = col[1] as u32;
            let b_u = col[2] as u32;

            for py in y0..y1 {
                let sy = (py - start_y) as usize;
                let src_row_base = sy * (dib_w as usize) * 4;
                let dst_row_base = (py as usize) * stride;
                for px in x0..x1 {
                    let sx = (px - start_x) as usize;
                    let off = src_row_base + sx * 4;
                    let b = dib_slice[off] as u32;
                    let g = dib_slice[off + 1] as u32;
                    let r = dib_slice[off + 2] as u32;
                    let cov = (r + g + b + 1) / 3;
                    if cov == 0 {
                        continue;
                    }
                    let eff_a = (alpha_u * cov + 127) / 255;
                    if eff_a == 0 {
                        continue;
                    }
                    let sr = ((r_u * eff_a + 127) / 255) as u8;
                    let sg = ((g_u * eff_a + 127) / 255) as u8;
                    let sb = ((b_u * eff_a + 127) / 255) as u8;
                    let sa = eff_a as u8;

                    let d = &mut pixels[dst_row_base + px as usize];
                    if sa == 255 {
                        *d = PremultipliedColorU8::from_rgba(sr, sg, sb, 255).unwrap();
                    } else {
                        let inv_a = 255 - eff_a;
                        let out_a = (sa as u32 + div255_tiny_skia(d.alpha() as u32 * inv_a) as u32)
                            .min(255) as u8;
                        let out_r = (sr as u32 + div255_tiny_skia(d.red() as u32 * inv_a) as u32)
                            .min(out_a as u32) as u8;
                        let out_g = (sg as u32 + div255_tiny_skia(d.green() as u32 * inv_a) as u32)
                            .min(out_a as u32) as u8;
                        let out_b = (sb as u32 + div255_tiny_skia(d.blue() as u32 * inv_a) as u32)
                            .min(out_a as u32) as u8;
                        if let Some(pm) = PremultipliedColorU8::from_rgba(out_r, out_g, out_b, out_a) {
                            *d = pm;
                        }
                    }
                }
            }
        }

        unsafe {
            SelectObject(hdc, old_bmp);
            SelectObject(hdc, old_font);
            DeleteObject(hbm);
            DeleteObject(hfont);
            DeleteDC(hdc);
        }
        true
    }
}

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
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        'a' => [0x00, 0x00, 0x0E, 0x01, 0x0F, 0x11, 0x0F],
        'b' => [0x10, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x1E],
        'c' => [0x00, 0x00, 0x0E, 0x10, 0x10, 0x11, 0x0E],
        'd' => [0x01, 0x01, 0x0F, 0x11, 0x11, 0x11, 0x0F],
        'e' => [0x00, 0x00, 0x0E, 0x11, 0x1F, 0x10, 0x0E],
        'f' => [0x06, 0x08, 0x1E, 0x08, 0x08, 0x08, 0x08],
        'g' => [0x00, 0x00, 0x0F, 0x11, 0x0F, 0x01, 0x0E],
        'h' => [0x10, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x11],
        'i' => [0x04, 0x00, 0x0C, 0x04, 0x04, 0x04, 0x0E],
        'j' => [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0C],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'l' => [0x0C, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'm' => [0x00, 0x00, 0x1A, 0x15, 0x15, 0x11, 0x11],
        'n' => [0x00, 0x00, 0x1E, 0x11, 0x11, 0x11, 0x11],
        'o' => [0x00, 0x00, 0x0E, 0x11, 0x11, 0x11, 0x0E],
        'p' => [0x00, 0x00, 0x1E, 0x11, 0x1E, 0x10, 0x10],
        'q' => [0x00, 0x00, 0x0F, 0x11, 0x0F, 0x01, 0x01],
        'r' => [0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10],
        's' => [0x00, 0x00, 0x0E, 0x10, 0x0E, 0x01, 0x1E],
        't' => [0x08, 0x08, 0x1E, 0x08, 0x08, 0x09, 0x06],
        'u' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0D],
        'v' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'w' => [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0A],
        'x' => [0x00, 0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11],
        'y' => [0x00, 0x00, 0x11, 0x11, 0x0F, 0x01, 0x0E],
        'z' => [0x00, 0x00, 0x1F, 0x02, 0x04, 0x08, 0x1F],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        '#' => [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A],
        _ => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    }
}

/// Renders the FineShot application icon as un-premultiplied RGBA8 pixels at `size x size`.
pub fn render_app_icon_rgba(size: u32) -> Vec<u8> {
    let mut pix = Pixmap::new(size, size).expect("valid icon dimensions");
    let scale = size as f32 / 32.0;

    draw_rounded_rect(
        &mut pix,
        0.0,
        0.0,
        size as f32,
        size as f32,
        6.0 * scale,
        [14, 165, 233, 255],
    );

    let fg_paint = paint_rgba([255, 255, 255, 255]);
    if let Some(rc) = Rect::from_xywh(7.0 * scale, 8.0 * scale, 18.0 * scale, 16.0 * scale) {
        let p = PathBuilder::from_rect(rc);
        let stroke = Stroke {
            width: 2.5 * scale,
            ..Stroke::default()
        };
        pix.stroke_path(&p, &fg_paint, &stroke, Transform::identity(), None);
    }
    if let Some(dot) = PathBuilder::from_circle(16.0 * scale, 16.0 * scale, 3.2 * scale) {
        pix.fill_path(&dot, &fg_paint, FillRule::Winding, Transform::identity(), None);
    }

    let mut rgba = pix.take();
    let (rgba_chunks, _) = rgba.as_chunks_mut::<4>();
    for px in rgba_chunks {
        let a = px[3];
        if a > 0 && a < 255 {
            let af = 255.0 / a as f32;
            px[0] = ((px[0] as f32 * af).round() as u32).min(255) as u8;
            px[1] = ((px[1] as f32 * af).round() as u32).min(255) as u8;
            px[2] = ((px[2] as f32 * af).round() as u32).min(255) as u8;
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw_bitmap_text_ref(
        pix: &mut Pixmap,
        text: &str,
        start_x: i32,
        start_y: i32,
        scale: i32,
        col: [u8; 4],
    ) {
        let paint = paint_rgba(col);
        for (idx, ch) in text.chars().enumerate() {
            let glyph = glyph_5x7(ch);
            let gx = start_x + idx as i32 * 6 * scale;
            for (row, bits) in glyph.iter().enumerate() {
                for bit in 0..5 {
                    if (bits >> (4 - bit)) & 1 == 1 {
                        let px = (gx + bit * scale) as f32;
                        let py = (start_y + row as i32 * scale) as f32;
                        if let Some(rc) = Rect::from_xywh(px, py, scale as f32, scale as f32) {
                            pix.fill_rect(rc, &paint, Transform::identity(), None);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn draw_bitmap_text_matches_tiny_skia_fill_rect_pixel_for_pixel() {
        for scale in [1, 2] {
            for col in [[248, 250, 252, 255], [56, 189, 248, 180]] {
                let mut fast = Pixmap::new(140, 32).unwrap();
                let mut ref_pix = Pixmap::new(140, 32).unwrap();
                draw_rounded_rect(&mut fast, 0.0, 0.0, 140.0, 32.0, 4.0, [24, 24, 27, 236]);
                draw_rounded_rect(&mut ref_pix, 0.0, 0.0, 140.0, 32.0, 4.0, [24, 24, 27, 236]);

                draw_bitmap_text(&mut fast, "1920 x 1080 px!", -3, 6, scale, col);
                draw_bitmap_text_ref(&mut ref_pix, "1920 x 1080 px!", -3, 6, scale, col);
                assert_eq!(
                    fast.data(),
                    ref_pix.data(),
                    "Mismatch for scale={scale}, col={col:?}"
                );
            }
        }
    }

    #[test]
    fn draw_text_renders_nonzero_pixels_for_all_fonts() {
        for &font in &UiFont::ALL {
            let (w, h) = measure_text(font, "#38BDF8", 2);
            assert!(w > 0 && h > 0, "Expected positive dimensions for {font:?}");
            let mut pix = Pixmap::new((w + 20) as u32, (h + 20) as u32).unwrap();
            draw_text(&mut pix, font, "#38BDF8", 4, 4, 2, [248, 250, 252, 255]);
            assert!(
                pix.data().iter().any(|&b| b != 0),
                "Expected non-zero pixels for {font:?}"
            );
        }
    }

    #[test]
    fn render_app_icon_rgba_produces_expected_buffer() {
        let rgba = render_app_icon_rgba(32);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        let (chunks, rem) = rgba.as_chunks::<4>();
        assert!(rem.is_empty());
        assert!(chunks.iter().any(|px| px[3] == 255));
    }
}

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use image::codecs::bmp::BmpEncoder;
use image::codecs::gif::GifEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::codecs::qoi::QoiEncoder;
use image::codecs::tga::TgaEncoder;
use image::codecs::tiff::TiffEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ColorType, ImageEncoder, RgbaImage};

use crate::config::SaveFormat;

/// Pixel payload handed to the async file-saving thread so raw captures avoid RGBA conversion
/// and annotated RGBA buffers can compact to RGB24 in place.
pub enum SavePayload {
    Rgb24 { data: Vec<u8>, w: u32, h: u32 },
    Rgba { data: Vec<u8>, w: u32, h: u32 },
}

/// Resolves the output format from `path`'s extension, falling back to `fallback`.
pub fn resolved_format(path: &Path, fallback: SaveFormat) -> SaveFormat {
    path.extension()
        .and_then(|e| e.to_str())
        .and_then(SaveFormat::from_ext)
        .unwrap_or(fallback)
}

/// Copies an `RgbaImage` directly to the OS clipboard.
pub fn copy_to_clipboard(image: &RgbaImage) -> Result<(), String> {
    copy_rgba_to_clipboard(image.as_raw(), image.width(), image.height())
}

#[cfg(target_os = "windows")]
mod clipboard {
    use std::mem::{size_of, zeroed};
    use std::ptr::copy_nonoverlapping;

    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::{ColorType, ImageEncoder};

    use crate::capture::VirtualCapture;
    use crate::tools::PixelRect;

    const CF_DIBV5: u32 = 17;
    const GMEM_MOVEABLE: u32 = 0x0002;
    const BI_BITFIELDS: u32 = 3;
    const LCS_S_RGB: u32 = 0x7352_4742;
    const LCS_GM_IMAGES: u32 = 4;

    #[allow(clippy::upper_case_acronyms)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CIEXYZ {
        ciexyz_x: i32,
        ciexyz_y: i32,
        ciexyz_z: i32,
    }

    #[allow(clippy::upper_case_acronyms)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CIEXYZTRIPLE {
        ciexyz_red: CIEXYZ,
        ciexyz_green: CIEXYZ,
        ciexyz_blue: CIEXYZ,
    }

    #[allow(clippy::upper_case_acronyms)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct BITMAPV5HEADER {
        b_v5_size: u32,
        b_v5_width: i32,
        b_v5_height: i32,
        b_v5_planes: u16,
        b_v5_bit_count: u16,
        b_v5_compression: u32,
        b_v5_size_image: u32,
        b_v5_x_pels_per_meter: i32,
        b_v5_y_pels_per_meter: i32,
        b_v5_clr_used: u32,
        b_v5_clr_important: u32,
        b_v5_red_mask: u32,
        b_v5_green_mask: u32,
        b_v5_blue_mask: u32,
        b_v5_alpha_mask: u32,
        b_v5_cs_type: u32,
        b_v5_endpoints: CIEXYZTRIPLE,
        b_v5_gamma_red: u32,
        b_v5_gamma_green: u32,
        b_v5_gamma_blue: u32,
        b_v5_intent: u32,
        b_v5_profile_data: u32,
        b_v5_profile_size: u32,
        b_v5_reserved: u32,
    }

    const _: () = assert!(size_of::<BITMAPV5HEADER>() == 124);

    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(hwnd_new_owner: isize) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(u_format: u32, h_mem: isize) -> isize;
        fn RegisterClipboardFormatW(lpsz_format: *const u16) -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> isize;
        fn GlobalLock(h_mem: isize) -> *mut u8;
        fn GlobalUnlock(h_mem: isize) -> i32;
        fn GlobalFree(h_mem: isize) -> isize;
    }

    struct ClipboardGuard;

    impl ClipboardGuard {
        fn open() -> Result<Self, String> {
            for attempt in 0..10 {
                if unsafe { OpenClipboard(0) } != 0 {
                    if unsafe { EmptyClipboard() } == 0 {
                        unsafe {
                            CloseClipboard();
                        }
                        return Err("EmptyClipboard failed".to_string());
                    }
                    return Ok(Self);
                }
                if attempt < 9 {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
            Err("Clipboard open failed".to_string())
        }
    }

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }

    fn set_clipboard_global(
        format: u32,
        bytes_len: usize,
        fill: impl FnOnce(&mut [u8]),
    ) -> Result<(), String> {
        let h_mem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes_len) };
        if h_mem == 0 {
            return Err("GlobalAlloc failed for clipboard".to_string());
        }
        let ptr = unsafe { GlobalLock(h_mem) };
        if ptr.is_null() {
            unsafe {
                GlobalFree(h_mem);
            }
            return Err("GlobalLock failed for clipboard".to_string());
        }
        let slice = unsafe { std::slice::from_raw_parts_mut(ptr, bytes_len) };
        fill(slice);
        unsafe {
            GlobalUnlock(h_mem);
        }
        if unsafe { SetClipboardData(format, h_mem) } == 0 {
            unsafe {
                GlobalFree(h_mem);
            }
            return Err("SetClipboardData failed".to_string());
        }
        Ok(())
    }

    fn make_dibv5_header(w: u32, h: u32) -> BITMAPV5HEADER {
        let mut hdr: BITMAPV5HEADER = unsafe { zeroed() };
        hdr.b_v5_size = size_of::<BITMAPV5HEADER>() as u32;
        hdr.b_v5_width = w as i32;
        // Positive height = bottom-up DIB for broad compatibility (e.g. MS Word/Paint).
        hdr.b_v5_height = h as i32;
        hdr.b_v5_planes = 1;
        hdr.b_v5_bit_count = 32;
        hdr.b_v5_compression = BI_BITFIELDS;
        hdr.b_v5_size_image = w.saturating_mul(h).saturating_mul(4);
        hdr.b_v5_red_mask = 0x00FF_0000;
        hdr.b_v5_green_mask = 0x0000_FF00;
        hdr.b_v5_blue_mask = 0x0000_00FF;
        hdr.b_v5_alpha_mask = 0xFF00_0000;
        hdr.b_v5_cs_type = LCS_S_RGB;
        hdr.b_v5_intent = LCS_GM_IMAGES;
        hdr
    }

    fn register_png_format() -> Option<u32> {
        const PNG_W: [u16; 4] = [b'P' as u16, b'N' as u16, b'G' as u16, 0];
        let fmt = unsafe { RegisterClipboardFormatW(PNG_W.as_ptr()) };
        if fmt == 0 { None } else { Some(fmt) }
    }

    fn write_dibv5_header(dst: &mut [u8], hdr: &BITMAPV5HEADER) {
        unsafe {
            copy_nonoverlapping((hdr as *const BITMAPV5HEADER).cast::<u8>(), dst.as_mut_ptr(), size_of::<BITMAPV5HEADER>());
        }
    }

    /// Copies a raw RGBA8 slice directly to the Windows clipboard (`PNG` + `CF_DIBV5`).
    pub fn copy_rgba_to_clipboard(rgba: &[u8], w: u32, h: u32) -> Result<(), String> {
        if w == 0 || h == 0 {
            return Err("Cannot copy empty image".to_string());
        }
        let rgb24 = super::rgba_to_rgb24(rgba);
        let mut png_bytes = Vec::new();
        PngEncoder::new_with_quality(&mut png_bytes, CompressionType::Fast, FilterType::Sub)
            .write_image(&rgb24, w, h, ColorType::Rgb8.into())
            .map_err(|e| format!("Clipboard PNG encode failed: {e}"))?;
        drop(rgb24);

        let _clip = ClipboardGuard::open()?;
        if let Some(png_fmt) = register_png_format() {
            set_clipboard_global(png_fmt, png_bytes.len(), |dst| {
                dst.copy_from_slice(&png_bytes);
            })?;
        }
        drop(png_bytes);

        let hdr = make_dibv5_header(w, h);
        let hdr_size = size_of::<BITMAPV5HEADER>();
        let row_bytes = (w as usize) * 4;
        let total = hdr_size + row_bytes * (h as usize);
        set_clipboard_global(CF_DIBV5, total, |dst| {
            write_dibv5_header(dst, &hdr);
            let pix_dst = &mut dst[hdr_size..];
            let rows_h = h as usize;
            for y in 0..rows_h {
                let src_row = &rgba[y * row_bytes..(y + 1) * row_bytes];
                let dst_y = rows_h - 1 - y;
                let dst_row = &mut pix_dst[dst_y * row_bytes..(dst_y + 1) * row_bytes];
                let (src_px, _) = src_row.as_chunks::<4>();
                let (dst_px, _) = dst_row.as_chunks_mut::<4>();
                for (sp, dp) in src_px.iter().zip(dst_px.iter_mut()) {
                    let argb = ((sp[3] as u32) << 24)
                        | ((sp[0] as u32) << 16)
                        | ((sp[1] as u32) << 8)
                        | (sp[2] as u32);
                    *dp = argb.to_le_bytes();
                }
            }
        })
    }

    /// Copies a capture region directly to the Windows clipboard without allocating an `RgbaImage`.
    pub fn copy_capture_region_to_clipboard(
        capture: &VirtualCapture,
        sel: PixelRect,
    ) -> Result<(), String> {
        let sel = sel.clamped_to(capture.width as i32, capture.height as i32);
        if sel.w <= 0 || sel.h <= 0 {
            return Err("Cannot copy empty region".to_string());
        }
        let w = sel.w as u32;
        let h = sel.h as u32;

        let mut rgb24 = vec![0u8; (w as usize) * (h as usize) * 3];
        capture.copy_rect_to_rgb24(sel, &mut rgb24);
        let mut png_bytes = Vec::new();
        PngEncoder::new_with_quality(&mut png_bytes, CompressionType::Fast, FilterType::Sub)
            .write_image(&rgb24, w, h, ColorType::Rgb8.into())
            .map_err(|e| format!("Clipboard PNG encode failed: {e}"))?;
        drop(rgb24);

        let _clip = ClipboardGuard::open()?;
        if let Some(png_fmt) = register_png_format() {
            set_clipboard_global(png_fmt, png_bytes.len(), |dst| {
                dst.copy_from_slice(&png_bytes);
            })?;
        }
        drop(png_bytes);

        let hdr = make_dibv5_header(w, h);
        let hdr_size = size_of::<BITMAPV5HEADER>();
        let sw = w as usize;
        let sh = h as usize;
        let row_bytes = sw * 4;
        let total = hdr_size + row_bytes * sh;

        let covered_by_one = capture.monitors.iter().any(|m| {
            sel.x >= m.bounds.x
                && sel.y >= m.bounds.y
                && sel.right() <= m.bounds.right()
                && sel.bottom() <= m.bounds.bottom()
        });

        set_clipboard_global(CF_DIBV5, total, |dst| {
            write_dibv5_header(dst, &hdr);
            let pix_dst = &mut dst[hdr_size..];
            if !covered_by_one {
                let (dst_chunks, _) = pix_dst.as_chunks_mut::<4>();
                dst_chunks.fill([0, 0, 0, 255]);
            }

            for mon in &capture.monitors {
                let ix0 = sel.x.max(mon.bounds.x);
                let iy0 = sel.y.max(mon.bounds.y);
                let ix1 = sel.right().min(mon.bounds.right());
                let iy1 = sel.bottom().min(mon.bounds.bottom());
                if ix0 >= ix1 || iy0 >= iy1 {
                    continue;
                }
                let mon_w = mon.bounds.w as usize;
                let cw = (ix1 - ix0) as usize;
                let src_x0 = (ix0 - mon.bounds.x) as usize;
                let dst_x0 = (ix0 - sel.x) as usize;

                for abs_y in iy0..iy1 {
                    let src_y = (abs_y - mon.bounds.y) as usize;
                    let dst_y = sh - 1 - (abs_y - sel.y) as usize;
                    let src_row = &mon.pixels_xrgb[src_y * mon_w + src_x0..];
                    let dst_row = &mut pix_dst[(dst_y * sw + dst_x0) * 4..];
                    let (dst_chunks, _) = dst_row[..cw * 4].as_chunks_mut::<4>();
                    for (&px, dp) in src_row.iter().zip(dst_chunks.iter_mut()) {
                        *dp = (px | 0xFF00_0000).to_le_bytes();
                    }
                }
            }
        })
    }
}

#[cfg(not(target_os = "windows"))]
mod clipboard {
    use std::borrow::Cow;

    use crate::capture::VirtualCapture;
    use crate::tools::PixelRect;

    pub fn copy_rgba_to_clipboard(rgba: &[u8], w: u32, h: u32) -> Result<(), String> {
        let mut clipboard =
            arboard::Clipboard::new().map_err(|e| format!("Clipboard init failed: {e}"))?;
        let img_data = arboard::ImageData {
            width: w as usize,
            height: h as usize,
            bytes: Cow::Borrowed(rgba),
        };
        clipboard
            .set_image(img_data)
            .map_err(|e| format!("Clipboard copy failed: {e}"))
    }

    pub fn copy_capture_region_to_clipboard(
        capture: &VirtualCapture,
        sel: PixelRect,
    ) -> Result<(), String> {
        let sel = sel.clamped_to(capture.width as i32, capture.height as i32);
        let w = sel.w.max(1) as u32;
        let h = sel.h.max(1) as u32;
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        if sel.w > 0 && sel.h > 0 {
            capture.copy_rect_to_rgba(sel, &mut rgba);
        }
        copy_rgba_to_clipboard(&rgba, w, h)
    }
}

pub use clipboard::{copy_capture_region_to_clipboard, copy_rgba_to_clipboard};

/// Generates a timestamped default filename such as `FineShot_2026-11-26_17-30-05.png`.
pub fn default_filename(ext: &str) -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (year, month, day, hour, min, sec) = unix_secs_to_utc_ymdhms(secs);
    format!("FineShot_{year:04}-{month:02}-{day:02}_{hour:02}-{min:02}-{sec:02}.{ext}")
}

/// Runs inside the isolated `--save-dialog <default_name> <default_ext>` child process so
/// Windows Explorer shell extensions never remain loaded in the background tray process.
pub fn run_save_dialog_subprocess(default_name: &str, default_ext: &str) {
    let default_format = SaveFormat::from_ext(default_ext).unwrap_or(SaveFormat::Png);
    let mut dialog = rfd::FileDialog::new()
        .set_title("Save Screenshot")
        .set_file_name(default_name)
        .add_filter(default_format.filter_name(), default_format.filter_exts());

    for &fmt in &SaveFormat::ALL {
        if fmt != default_format {
            dialog = dialog.add_filter(fmt.filter_name(), fmt.filter_exts());
        }
    }

    if let Some(mut path) = dialog.save_file() {
        if path.extension().is_none() {
            path.set_extension(default_format.ext());
        }
        println!("{}", path.to_string_lossy());
    }
}

/// Spawns `current_exe() --save-dialog <default_name> <default_ext>` to pick a destination
/// path without loading Explorer shell DLLs into the tray daemon process.
pub fn pick_save_path_isolated(default_format: SaveFormat) -> Result<Option<PathBuf>, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    let default_name = default_filename(default_format.ext());
    let output = Command::new(exe)
        .args(["--save-dialog", &default_name, default_format.ext()])
        .output()
        .map_err(|e| format!("Failed to launch save dialog process: {e}"))?;

    if !output.status.success() {
        return Err(format!("Save dialog process exited with {}", output.status));
    }

    let chosen = String::from_utf8_lossy(&output.stdout);
    let trimmed = chosen.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(trimmed)))
    }
}

/// Encodes and writes an `RgbaImage` to `path` based on its file extension.
#[allow(dead_code)]
pub fn save_image_to_path(
    image: &RgbaImage,
    path: &Path,
    fallback: SaveFormat,
) -> Result<(), String> {
    let (w, h) = image.dimensions();
    save_raw_to_path(image.as_raw(), w, h, ColorType::Rgba8, path, fallback)
}

/// Encodes and writes an owned `SavePayload` to `path`, compacting RGBA to RGB24 in-place.
pub fn save_payload_to_path(
    payload: SavePayload,
    path: &Path,
    fallback: SaveFormat,
) -> Result<(), String> {
    let format = resolved_format(path, fallback);
    let file = File::create(path).map_err(|e| format!("Failed to create file: {e}"))?;
    let mut writer = BufWriter::with_capacity(64 * 1024, file);

    if format == SaveFormat::Gif {
        match payload {
            SavePayload::Rgba { data, w, h } => {
                encode_gif(&mut writer, &data, w, h)?;
            }
            SavePayload::Rgb24 { data, w, h } => {
                let rgba = rgb24_to_rgba(&data);
                encode_gif(&mut writer, &rgba, w, h)?;
            }
        }
        return Ok(());
    }

    let (rgb_buf, w, h) = match payload {
        SavePayload::Rgb24 { data, w, h } => (data, w, h),
        SavePayload::Rgba { mut data, w, h } => {
            compact_rgba_to_rgb24_in_place(&mut data);
            (data, w, h)
        }
    };
    encode_rgb24_format(&mut writer, &rgb_buf, w, h, format)
}

fn compact_rgba_to_rgb24_in_place(buf: &mut Vec<u8>) {
    let pixels = buf.len() / 4;
    for i in 0..pixels {
        let src = i * 4;
        let dst = i * 3;
        buf[dst] = buf[src];
        buf[dst + 1] = buf[src + 1];
        buf[dst + 2] = buf[src + 2];
    }
    buf.truncate(pixels * 3);
}

fn rgba_to_rgb24(rgba: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((rgba.len() / 4) * 3);
    let (chunks, _) = rgba.as_chunks::<4>();
    for px in chunks {
        rgb.extend_from_slice(&[px[0], px[1], px[2]]);
    }
    rgb
}

fn rgb24_to_rgba(rgb: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((rgb.len() / 3) * 4);
    let (chunks, _) = rgb.as_chunks::<3>();
    for px in chunks {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    rgba
}

fn encode_gif<W: std::io::Write>(writer: &mut W, rgba: &[u8], w: u32, h: u32) -> Result<(), String> {
    let mut encoder = GifEncoder::new(writer);
    encoder
        .encode(rgba, w, h, ColorType::Rgba8.into())
        .map_err(|e| format!("GIF encoding failed: {e}"))
}

fn encode_rgb24_format<W: std::io::Write + std::io::Seek>(
    writer: &mut W,
    rgb_slice: &[u8],
    w: u32,
    h: u32,
    format: SaveFormat,
) -> Result<(), String> {
    match format {
        SaveFormat::Png => {
            let encoder =
                PngEncoder::new_with_quality(writer, CompressionType::Fast, FilterType::Sub);
            encoder
                .write_image(rgb_slice, w, h, ColorType::Rgb8.into())
                .map_err(|e| format!("PNG encoding failed: {e}"))?;
        }
        SaveFormat::Jpeg => {
            let encoder = JpegEncoder::new_with_quality(writer, 100);
            encoder
                .write_image(rgb_slice, w, h, ColorType::Rgb8.into())
                .map_err(|e| format!("JPEG encoding failed: {e}"))?;
        }
        SaveFormat::Webp => {
            let encoder = WebPEncoder::new_lossless(writer);
            encoder
                .write_image(rgb_slice, w, h, ColorType::Rgb8.into())
                .map_err(|e| format!("WebP encoding failed: {e}"))?;
        }
        SaveFormat::Bmp => {
            let encoder = BmpEncoder::new(writer);
            encoder
                .write_image(rgb_slice, w, h, ColorType::Rgb8.into())
                .map_err(|e| format!("BMP encoding failed: {e}"))?;
        }
        SaveFormat::Tiff => {
            let encoder = TiffEncoder::new(writer);
            encoder
                .write_image(rgb_slice, w, h, ColorType::Rgb8.into())
                .map_err(|e| format!("TIFF encoding failed: {e}"))?;
        }
        SaveFormat::Qoi => {
            let encoder = QoiEncoder::new(writer);
            encoder
                .write_image(rgb_slice, w, h, ColorType::Rgb8.into())
                .map_err(|e| format!("QOI encoding failed: {e}"))?;
        }
        SaveFormat::Tga => {
            let encoder = TgaEncoder::new(writer);
            encoder
                .write_image(rgb_slice, w, h, ColorType::Rgb8.into())
                .map_err(|e| format!("TGA encoding failed: {e}"))?;
        }
        SaveFormat::Gif => unreachable!(),
    }
    Ok(())
}

#[allow(dead_code)]
fn save_raw_to_path(
    raw: &[u8],
    w: u32,
    h: u32,
    color_type: ColorType,
    path: &Path,
    fallback: SaveFormat,
) -> Result<(), String> {
    let format = resolved_format(path, fallback);

    let file = File::create(path).map_err(|e| format!("Failed to create file: {e}"))?;
    let mut writer = BufWriter::with_capacity(64 * 1024, file);

    if format == SaveFormat::Gif {
        let owned_rgba;
        let rgba_slice = match color_type {
            ColorType::Rgba8 => raw,
            _ => {
                owned_rgba = rgb24_to_rgba(raw);
                &owned_rgba
            }
        };
        return encode_gif(&mut writer, rgba_slice, w, h);
    }

    // All opaque screenshot formats strip alpha -> Rgb8 to cut encode CPU & file size by ~20%.
    let owned_rgb;
    let rgb_slice = match color_type {
        ColorType::Rgb8 => raw,
        _ => {
            owned_rgb = rgba_to_rgb24(raw);
            &owned_rgb
        }
    };

    encode_rgb24_format(&mut writer, rgb_slice, w, h, format)
}

/// Converts Unix epoch seconds to (year, month, day, hour, minute, second) in UTC
/// using Howard Hinnant's civil-from-days algorithm without external date crates.
fn unix_secs_to_utc_ymdhms(secs: i64) -> (i32, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u32;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;

    (year, m as u32, d as u32, hour, min, sec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn epoch_zero_formats_correctly() {
        assert_eq!(unix_secs_to_utc_ymdhms(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(
            unix_secs_to_utc_ymdhms(1_700_000_000),
            (2023, 11, 14, 22, 13, 20)
        );
    }

    #[test]
    fn default_filename_has_expected_prefix_and_extension() {
        let name = default_filename("webp");
        assert!(name.starts_with("FineShot_"));
        assert!(name.ends_with(".webp"));
    }

    #[test]
    fn encodes_all_supported_formats_to_disk() {
        let img = RgbaImage::from_pixel(16, 16, Rgba([40, 120, 200, 255]));
        let tmp = std::env::temp_dir().join("fineshot_format_tests");
        let _ = std::fs::create_dir_all(&tmp);

        for &fmt in &SaveFormat::ALL {
            let path = tmp.join(format!("test_out.{}", fmt.ext()));
            save_image_to_path(&img, &path, fmt)
                .unwrap_or_else(|e| panic!("Failed to encode {:?}: {e}", fmt));
            let meta = std::fs::metadata(&path).unwrap();
            assert!(meta.len() > 0, "Empty output for {:?}", fmt);
            let _ = std::fs::remove_file(&path);
        }
        let _ = std::fs::remove_dir(&tmp);
    }

    #[test]
    fn encodes_rgb24_formats_directly_without_rgba_conversion() {
        let mut rgb = Vec::with_capacity(16 * 16 * 3);
        for _ in 0..(16 * 16) {
            rgb.extend_from_slice(&[30, 140, 220]);
        }
        let tmp = std::env::temp_dir().join("fineshot_rgb24_tests");
        let _ = std::fs::create_dir_all(&tmp);

        for &fmt in &SaveFormat::ALL {
            let path = tmp.join(format!("test_rgb.{}", fmt.ext()));
            save_raw_to_path(&rgb, 16, 16, ColorType::Rgb8, &path, fmt)
                .unwrap_or_else(|e| panic!("Failed RGB24 encode {:?}: {e}", fmt));
            assert!(std::fs::metadata(&path).unwrap().len() > 0);
            let _ = std::fs::remove_file(&path);
        }
        let _ = std::fs::remove_dir(&tmp);
    }

    #[test]
    fn compact_rgba_to_rgb24_in_place_matches_allocating_copy() {
        let mut rgba = Vec::with_capacity(64 * 4);
        for i in 0..64u8 {
            rgba.extend_from_slice(&[i.wrapping_mul(3), i.wrapping_mul(7), i.wrapping_mul(11), 255]);
        }
        let expected = rgba_to_rgb24(&rgba);
        compact_rgba_to_rgb24_in_place(&mut rgba);
        assert_eq!(rgba, expected);
    }

    #[test]
    fn lossless_formats_roundtrip_bit_exact_and_jpeg_is_max_quality() {
        let w = 24u32;
        let h = 24u32;
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let r = ((x * 11 + y * 3) % 256) as u8;
                let g = ((x * 5 + y * 13) % 256) as u8;
                let b = ((x * 17 + y * 7) % 256) as u8;
                rgb.extend_from_slice(&[r, g, b]);
            }
        }

        let tmp = std::env::temp_dir().join("fineshot_quality_roundtrip_tests");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let lossless_formats = [
            (SaveFormat::Png, image::ImageFormat::Png),
            (SaveFormat::Webp, image::ImageFormat::WebP),
            (SaveFormat::Bmp, image::ImageFormat::Bmp),
            (SaveFormat::Tiff, image::ImageFormat::Tiff),
            (SaveFormat::Qoi, image::ImageFormat::Qoi),
            (SaveFormat::Tga, image::ImageFormat::Tga),
        ];

        for (fmt, img_fmt) in lossless_formats {
            let path = tmp.join(format!("lossless.{}", fmt.ext()));
            save_payload_to_path(
                SavePayload::Rgb24 {
                    data: rgb.clone(),
                    w,
                    h,
                },
                &path,
                fmt,
            )
            .unwrap_or_else(|e| panic!("Save failed for {:?}: {e}", fmt));

            let bytes = std::fs::read(&path).unwrap();
            let decoded = image::load_from_memory_with_format(&bytes, img_fmt)
                .unwrap_or_else(|e| panic!("Decode failed for {:?}: {e}", fmt))
                .to_rgb8();
            assert_eq!(decoded.dimensions(), (w, h));
            assert_eq!(
                decoded.as_raw(),
                &rgb,
                "Pixel mismatch in lossless format {:?}",
                fmt
            );
            let _ = std::fs::remove_file(&path);
        }

        // Verify JPEG quality=100 4:4:4 fidelity on smooth gradient.
        let mut smooth_rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                smooth_rgb.extend_from_slice(&[(x * 8) as u8, (y * 8) as u8, ((x + y) * 4) as u8]);
            }
        }
        let jpg_path = tmp.join("quality100.jpg");
        save_payload_to_path(
            SavePayload::Rgb24 {
                data: smooth_rgb.clone(),
                w,
                h,
            },
            &jpg_path,
            SaveFormat::Jpeg,
        )
        .unwrap();
        let jpg_bytes = std::fs::read(&jpg_path).unwrap();
        let decoded_jpg = image::load_from_memory(&jpg_bytes).unwrap().to_rgb8();
        let max_err = smooth_rgb
            .iter()
            .zip(decoded_jpg.as_raw().iter())
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        assert!(max_err <= 3, "Expected JPEG q=100 max error <= 3, got {max_err}");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}

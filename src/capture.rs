use crate::tools::PixelRect;

/// Per-monitor capture slice stored in native `0x00RRGGBB` XRGB format for instant
/// `softbuffer` blits and zero stitched bounding-box padding on multi-monitor layouts.
pub struct CapturedMonitor {
    /// OS physical top-left X coordinate (used to position the per-monitor window).
    pub screen_x: i32,
    /// OS physical top-left Y coordinate (used to position the per-monitor window).
    pub screen_y: i32,
    /// Rectangle in unified virtual-desktop coordinates (origin at `0, 0`).
    pub bounds: PixelRect,
    /// Native `0x00RRGGBB` pixels (`bounds.w * bounds.h`).
    pub pixels_xrgb: Vec<u32>,
}

/// Multi-monitor virtual desktop capture holding separate per-monitor XRGB buffers.
pub struct VirtualCapture {
    /// Virtual desktop bounding-box width in physical pixels.
    pub width: u32,
    /// Virtual desktop bounding-box height in physical pixels.
    pub height: u32,
    /// Per-monitor captures with zero dead-space padding between mismatched monitors.
    pub monitors: Vec<CapturedMonitor>,
}

impl VirtualCapture {
    /// Samples the RGB colour of the captured pixel at virtual-desktop coordinates `(x, y)`.
    pub fn sample_rgb(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        for mon in &self.monitors {
            if mon.bounds.contains(x, y) {
                let lx = (x - mon.bounds.x) as usize;
                let ly = (y - mon.bounds.y) as usize;
                let idx = ly * mon.bounds.w as usize + lx;
                if let Some(&px) = mon.pixels_xrgb.get(idx) {
                    return Some([
                        ((px >> 16) & 0xFF) as u8,
                        ((px >> 8) & 0xFF) as u8,
                        (px & 0xFF) as u8,
                    ]);
                }
            }
        }
        None
    }

    /// Copies pixels inside `sel` (unified virtual-desktop coordinates) into a tightly packed
    /// `[R, G, B, 255]` `RgbaImage` buffer of size `sel.w * sel.h`.
    pub fn copy_rect_to_rgba(&self, sel: PixelRect, dst_rgba: &mut [u8]) {
        self.copy_rect(sel, dst_rgba, |px| {
            let [_, r, g, b] = px.to_be_bytes();
            [r, g, b, 255]
        });
    }

    /// Copies pixels inside `sel` (unified virtual-desktop coordinates) directly into a tightly
    /// packed `[R, G, B]` buffer of size `sel.w * sel.h * 3` without an RGBA intermediate.
    pub fn copy_rect_to_rgb24(&self, sel: PixelRect, dst_rgb: &mut [u8]) {
        self.copy_rect(sel, dst_rgb, |px| {
            let [_, r, g, b] = px.to_be_bytes();
            [r, g, b]
        });
    }

    /// Preserve destination pixels in monitor gaps and let later monitors win overlaps.
    /// The pixel width and conversion are specialised at compile time.
    fn copy_rect<const N: usize>(
        &self,
        sel: PixelRect,
        dst: &mut [u8],
        convert: impl Fn(u32) -> [u8; N],
    ) {
        let sw = sel.w as usize;
        let (pixels, _) = dst.as_chunks_mut::<N>();
        for mon in &self.monitors {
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
                let dst_y = (abs_y - sel.y) as usize;
                let src_row = &mon.pixels_xrgb[src_y * mon_w + src_x0..];
                let start = dst_y * sw + dst_x0;
                let dst_row = &mut pixels[start..start + cw];
                for (&px, dp) in src_row.iter().zip(dst_row) {
                    *dp = convert(px);
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::mem::{size_of, zeroed};
    use std::ptr::null;

    use super::{CapturedMonitor, PixelRect, VirtualCapture};

    const ENUM_CURRENT_SETTINGS: u32 = u32::MAX;
    const SRCCOPY: u32 = 0x00CC_0020;
    const DIB_RGB_COLORS: u32 = 0;
    const BI_RGB: u32 = 0;

    #[allow(clippy::upper_case_acronyms)]
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[allow(clippy::upper_case_acronyms)]
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct MONITORINFO {
        cb_size: u32,
        rc_monitor: RECT,
        rc_work: RECT,
        dw_flags: u32,
    }

    #[allow(clippy::upper_case_acronyms)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MONITORINFOEXW {
        monitor_info: MONITORINFO,
        sz_device: [u16; 32],
    }

    impl Default for MONITORINFOEXW {
        fn default() -> Self {
            unsafe { zeroed() }
        }
    }

    #[allow(clippy::upper_case_acronyms)]
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DEVMODEW {
        dm_device_name: [u16; 32],
        dm_spec_version: u16,
        dm_driver_version: u16,
        dm_size: u16,
        dm_driver_extra: u16,
        dm_fields: u32,
        dm_position_x: i32,
        dm_position_y: i32,
        dm_display_orientation: u32,
        dm_display_fixed_output: u32,
        dm_color: i16,
        dm_duplex: i16,
        dm_y_resolution: i16,
        dm_tt_option: i16,
        dm_collate: i16,
        dm_form_name: [u16; 32],
        dm_log_pixels: u16,
        dm_bits_per_pel: u32,
        dm_pels_width: u32,
        dm_pels_height: u32,
        dm_display_flags: u32,
        dm_display_frequency: u32,
        dm_icm_method: u32,
        dm_icm_intent: u32,
        dm_media_type: u32,
        dm_dither_type: u32,
        dm_reserved1: u32,
        dm_reserved2: u32,
        dm_panning_width: u32,
        dm_panning_height: u32,
    }

    impl Default for DEVMODEW {
        fn default() -> Self {
            unsafe { zeroed() }
        }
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

    const _: () = assert!(size_of::<RECT>() == 16);
    const _: () = assert!(size_of::<MONITORINFOEXW>() == 104);
    const _: () = assert!(size_of::<DEVMODEW>() == 220);
    const _: () = assert!(size_of::<BITMAPINFOHEADER>() == 40);

    type EnumMonitorProc =
        unsafe extern "system" fn(h_monitor: isize, hdc: isize, lprc: *mut RECT, lparam: isize) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLastError() -> u32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumDisplayMonitors(
            hdc: isize,
            lprc_clip: *const RECT,
            lpfn_enum: EnumMonitorProc,
            dw_data: isize,
        ) -> i32;
        fn GetMonitorInfoW(h_monitor: isize, lpmi: *mut MONITORINFOEXW) -> i32;
        fn EnumDisplaySettingsW(
            lpsz_device_name: *const u16,
            i_mode_num: u32,
            lp_dev_mode: *mut DEVMODEW,
        ) -> i32;
        fn GetDesktopWindow() -> isize;
        fn GetWindowDC(hwnd: isize) -> isize;
        fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(hdc: isize) -> isize;
        fn DeleteDC(hdc: isize) -> i32;
        fn CreateCompatibleBitmap(hdc: isize, cx: i32, cy: i32) -> isize;
        fn SelectObject(hdc: isize, h: isize) -> isize;
        fn DeleteObject(ho: isize) -> i32;
        fn BitBlt(
            hdc: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            hdc_src: isize,
            x1: i32,
            y1: i32,
            rop: u32,
        ) -> i32;
        fn GetDIBits(
            hdc: isize,
            hbm: isize,
            start: u32,
            c_lines: u32,
            lpv_bits: *mut u8,
            lpbmi: *mut BITMAPINFO,
            usage: u32,
        ) -> i32;
    }

    unsafe extern "system" fn monitor_enum_proc(
        h_monitor: isize,
        _hdc: isize,
        _lprc: *mut RECT,
        lparam: isize,
    ) -> i32 {
        let list = unsafe { &mut *(lparam as *mut Vec<isize>) };
        list.push(h_monitor);
        1
    }

    pub(super) struct ScreenDcGuard {
        pub(super) hwnd: isize,
        pub(super) hdc: isize,
    }
    impl Drop for ScreenDcGuard {
        fn drop(&mut self) {
            if self.hdc != 0 {
                unsafe {
                    ReleaseDC(self.hwnd, self.hdc);
                }
            }
        }
    }

    pub(super) struct MemDcGuard(pub(super) isize);
    impl Drop for MemDcGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe {
                    DeleteDC(self.0);
                }
            }
        }
    }

    pub(super) struct BitmapGuard(pub(super) isize);
    impl Drop for BitmapGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe {
                    DeleteObject(self.0);
                }
            }
        }
    }

    pub(super) struct MonitorMeta {
        pub(super) x: i32,
        pub(super) y: i32,
        pub(super) width: u32,
        pub(super) height: u32,
    }

    pub(super) fn open_screen_and_mem_dc() -> Result<(ScreenDcGuard, MemDcGuard), String> {
        let desktop_hwnd = unsafe { GetDesktopWindow() };
        let hdc_screen = ScreenDcGuard {
            hwnd: desktop_hwnd,
            hdc: unsafe { GetWindowDC(desktop_hwnd) },
        };
        if hdc_screen.hdc == 0 {
            return Err(format!("GetWindowDC failed (err {})", unsafe { GetLastError() }));
        }
        let hdc_mem = MemDcGuard(unsafe { CreateCompatibleDC(hdc_screen.hdc) });
        if hdc_mem.0 == 0 {
            return Err(format!("CreateCompatibleDC failed (err {})", unsafe { GetLastError() }));
        }
        Ok((hdc_screen, hdc_mem))
    }

    pub(super) fn enumerate_monitors() -> Result<Vec<MonitorMeta>, String> {
        let mut hmonitors: Vec<isize> = Vec::with_capacity(4);
        let ok = unsafe {
            EnumDisplayMonitors(
                0,
                null(),
                monitor_enum_proc,
                (&mut hmonitors as *mut Vec<isize>) as isize,
            )
        };
        if ok == 0 {
            return Err("Failed to enumerate monitors".to_string());
        }
        if hmonitors.is_empty() {
            return Err("No monitors detected".to_string());
        }

        let mut metas = Vec::with_capacity(hmonitors.len());
        for h_mon in hmonitors {
            let mut info = MONITORINFOEXW::default();
            info.monitor_info.cb_size = size_of::<MONITORINFOEXW>() as u32;
            if unsafe { GetMonitorInfoW(h_mon, &mut info) } == 0 {
                return Err("GetMonitorInfoW failed".to_string());
            }

            let mut dev_mode = DEVMODEW {
                dm_size: size_of::<DEVMODEW>() as u16,
                ..DEVMODEW::default()
            };
            let (x, y, width, height) = if unsafe {
                EnumDisplaySettingsW(
                    info.sz_device.as_ptr(),
                    ENUM_CURRENT_SETTINGS,
                    &mut dev_mode,
                )
            } != 0
                && dev_mode.dm_pels_width > 0
                && dev_mode.dm_pels_height > 0
            {
                (
                    dev_mode.dm_position_x,
                    dev_mode.dm_position_y,
                    dev_mode.dm_pels_width,
                    dev_mode.dm_pels_height,
                )
            } else {
                let rc = info.monitor_info.rc_monitor;
                (
                    rc.left,
                    rc.top,
                    (rc.right - rc.left).max(1) as u32,
                    (rc.bottom - rc.top).max(1) as u32,
                )
            };

            metas.push(MonitorMeta {
                x,
                y,
                width: width.max(1),
                height: height.max(1),
            });
        }
        Ok(metas)
    }

    pub(super) fn read_bitmap_top_down_xrgb(
        hdc_mem: isize,
        h_bitmap: isize,
        w: i32,
        h: i32,
    ) -> Result<Vec<u32>, String> {
        let pixel_count = (w as usize) * (h as usize);
        let mut pixels_xrgb = vec![0u32; pixel_count];
        let mut bmi = BITMAPINFO {
            bmi_header: BITMAPINFOHEADER {
                bi_size: size_of::<BITMAPINFOHEADER>() as u32,
                bi_width: w,
                bi_height: -h,
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: BI_RGB,
                bi_size_image: (pixel_count * 4) as u32,
                ..BITMAPINFOHEADER::default()
            },
            bmi_colors: [0],
        };

        let scanlines = unsafe {
            GetDIBits(
                hdc_mem,
                h_bitmap,
                0,
                h as u32,
                pixels_xrgb.as_mut_ptr().cast(),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        if scanlines == 0 {
            return Err(format!("GetDIBits failed (err {})", unsafe { GetLastError() }));
        }
        Ok(pixels_xrgb)
    }

    pub(super) fn create_compatible_bitmap_guard(hdc_screen: isize, w: i32, h: i32) -> Result<BitmapGuard, String> {
        let h_bitmap = BitmapGuard(unsafe { CreateCompatibleBitmap(hdc_screen, w, h) });
        if h_bitmap.0 == 0 {
            return Err(format!("CreateCompatibleBitmap failed (err {})", unsafe { GetLastError() }));
        }
        Ok(h_bitmap)
    }

    #[cfg(test)]
    pub(super) unsafe fn select_object(hdc: isize, obj: isize) -> isize {
        unsafe { SelectObject(hdc, obj) }
    }

    /// Enumerates all active Windows monitors and captures each directly into `0x00RRGGBB` XRGB.
    pub fn capture_virtual_desktop() -> Result<VirtualCapture, String> {
        let metas = enumerate_monitors()?;

        let min_x = metas.iter().map(|m| m.x).min().unwrap_or(0);
        let min_y = metas.iter().map(|m| m.y).min().unwrap_or(0);
        let max_x = metas
            .iter()
            .map(|m| m.x + m.width as i32)
            .max()
            .unwrap_or(0);
        let max_y = metas
            .iter()
            .map(|m| m.y + m.height as i32)
            .max()
            .unwrap_or(0);

        let total_w = (max_x - min_x).max(1) as u32;
        let total_h = (max_y - min_y).max(1) as u32;

        let (hdc_screen, hdc_mem) = open_screen_and_mem_dc()?;

        let mut monitors = Vec::with_capacity(metas.len());
        for meta in metas {
            let w = meta.width as i32;
            let h = meta.height as i32;
            let h_bitmap = create_compatible_bitmap_guard(hdc_screen.hdc, w, h)?;

            let old_obj = unsafe { SelectObject(hdc_mem.0, h_bitmap.0) };
            let blit_ok = unsafe {
                BitBlt(
                    hdc_mem.0,
                    0,
                    0,
                    w,
                    h,
                    hdc_screen.hdc,
                    meta.x,
                    meta.y,
                    SRCCOPY,
                )
            };
            // Unselect bitmap from memory DC before GetDIBits per Win32 documentation.
            unsafe {
                SelectObject(hdc_mem.0, old_obj);
            }
            if blit_ok == 0 {
                return Err(format!("BitBlt screen capture failed (err {})", unsafe { GetLastError() }));
            }

            let pixels_xrgb = read_bitmap_top_down_xrgb(hdc_mem.0, h_bitmap.0, w, h)?;

            monitors.push(CapturedMonitor {
                screen_x: meta.x,
                screen_y: meta.y,
                bounds: PixelRect {
                    x: meta.x - min_x,
                    y: meta.y - min_y,
                    w,
                    h,
                },
                pixels_xrgb,
            });
        }

        Ok(VirtualCapture {
            width: total_w,
            height: total_h,
            monitors,
        })
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use xcap::Monitor;

    use super::{CapturedMonitor, PixelRect, VirtualCapture};

    struct MonitorMeta {
        monitor: Monitor,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    }

    /// Enumerates all active monitors and captures each into its own `0x00RRGGBB` XRGB buffer.
    pub fn capture_virtual_desktop() -> Result<VirtualCapture, String> {
        let raw_monitors =
            Monitor::all().map_err(|e| format!("Failed to enumerate monitors: {e}"))?;
        if raw_monitors.is_empty() {
            return Err("No monitors detected".to_string());
        }

        let mut metas = Vec::with_capacity(raw_monitors.len());
        for monitor in raw_monitors {
            let raw_x = monitor.x().map_err(|e| format!("Monitor x failed: {e}"))?;
            let raw_y = monitor.y().map_err(|e| format!("Monitor y failed: {e}"))?;
            let raw_w = monitor.width().map_err(|e| format!("Monitor width failed: {e}"))?;
            let raw_h = monitor.height().map_err(|e| format!("Monitor height failed: {e}"))?;

            #[cfg(target_os = "macos")]
            let (x, y, width, height) = {
                let sf = monitor.scale_factor().unwrap_or(1.0) as f64;
                (
                    (raw_x as f64 * sf).round() as i32,
                    (raw_y as f64 * sf).round() as i32,
                    ((raw_w as f64 * sf).round() as u32).max(1),
                    ((raw_h as f64 * sf).round() as u32).max(1),
                )
            };
            #[cfg(not(target_os = "macos"))]
            let (x, y, width, height) = (raw_x, raw_y, raw_w.max(1), raw_h.max(1));

            metas.push(MonitorMeta {
                monitor,
                x,
                y,
                width,
                height,
            });
        }

        let min_x = metas.iter().map(|m| m.x).min().unwrap_or(0);
        let min_y = metas.iter().map(|m| m.y).min().unwrap_or(0);
        let max_x = metas
            .iter()
            .map(|m| m.x + m.width as i32)
            .max()
            .unwrap_or(0);
        let max_y = metas
            .iter()
            .map(|m| m.y + m.height as i32)
            .max()
            .unwrap_or(0);

        let total_w = (max_x - min_x).max(1) as u32;
        let total_h = (max_y - min_y).max(1) as u32;

        let mut monitors = Vec::with_capacity(metas.len());
        for meta in metas {
            let image = meta
                .monitor
                .capture_image()
                .map_err(|e| format!("Monitor capture failed: {e}"))?;
            let w = image.width().max(1);
            let h = image.height().max(1);
            let raw = image.into_raw();
            let (px_chunks, _) = raw.as_chunks::<4>();
            let pixels_xrgb = px_chunks
                .iter()
                .map(|&[r, g, b, _]| u32::from_be_bytes([0, r, g, b]))
                .collect();

            monitors.push(CapturedMonitor {
                screen_x: meta.x,
                screen_y: meta.y,
                bounds: PixelRect {
                    x: meta.x - min_x,
                    y: meta.y - min_y,
                    w: w as i32,
                    h: h as i32,
                },
                pixels_xrgb,
            });
        }

        Ok(VirtualCapture {
            width: total_w,
            height: total_h,
            monitors,
        })
    }
}

pub use platform::capture_virtual_desktop;

#[cfg(test)]
mod tests {
    use super::*;

    fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
        ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
    }

    #[test]
    fn copy_rect_to_rgba_and_rgb24_handle_multimonitor_and_dead_space() {
        let mon_left = CapturedMonitor {
            screen_x: 0,
            screen_y: 0,
            bounds: PixelRect { x: 0, y: 0, w: 4, h: 4 },
            pixels_xrgb: vec![pack_rgb(10, 20, 30); 16],
        };
        let mon_right = CapturedMonitor {
            screen_x: 4,
            screen_y: 1,
            bounds: PixelRect { x: 4, y: 1, w: 4, h: 3 },
            pixels_xrgb: vec![pack_rgb(200, 150, 100); 12],
        };
        let cap = VirtualCapture {
            width: 8,
            height: 4,
            monitors: vec![mon_left, mon_right],
        };

        let sel = PixelRect { x: 2, y: 0, w: 4, h: 3 };
        let mut rgba = vec![0u8; 4 * 3 * 4];
        cap.copy_rect_to_rgba(sel, &mut rgba);
        let mut rgb24 = vec![0u8; 4 * 3 * 3];
        cap.copy_rect_to_rgb24(sel, &mut rgb24);

        // Row 0: left monitor (x=2,3) + dead space (x=4,5)
        assert_eq!(&rgba[0..4], &[10, 20, 30, 255]);
        assert_eq!(&rgba[4..8], &[10, 20, 30, 255]);
        assert_eq!(&rgba[8..12], &[0, 0, 0, 0]);
        assert_eq!(&rgb24[0..3], &[10, 20, 30]);
        assert_eq!(&rgb24[3..6], &[10, 20, 30]);
        assert_eq!(&rgb24[6..9], &[0, 0, 0]);

        // Row 1: left monitor (x=2,3) + right monitor (x=4,5)
        let row1_rgba = &rgba[16..32];
        assert_eq!(&row1_rgba[0..4], &[10, 20, 30, 255]);
        assert_eq!(&row1_rgba[8..12], &[200, 150, 100, 255]);
        let row1_rgb = &rgb24[12..24];
        assert_eq!(&row1_rgb[0..3], &[10, 20, 30]);
        assert_eq!(&row1_rgb[6..9], &[200, 150, 100]);

        assert_eq!(cap.sample_rgb(1, 1), Some([10, 20, 30]));
        assert_eq!(cap.sample_rgb(5, 2), Some([200, 150, 100]));
        assert_eq!(cap.sample_rgb(4, 0), None);
    }

    #[test]
    fn copy_rect_preserves_gaps_and_ignores_xrgb_high_bytes_on_overlapping_monitors() {
        let left = CapturedMonitor {
            screen_x: -2,
            screen_y: 0,
            bounds: PixelRect { x: 0, y: 0, w: 3, h: 2 },
            pixels_xrgb: vec![0xFF00_0000, 0x1001_0203, 0x0405_0607, 0, 0x8008_090A, 0x7F0B_0C0D],
        };
        let right = CapturedMonitor {
            screen_x: 0,
            screen_y: 1,
            bounds: PixelRect { x: 2, y: 1, w: 2, h: 1 },
            pixels_xrgb: vec![0xFF11_1213, 0x4014_1516],
        };
        let cap = VirtualCapture { width: 4, height: 2, monitors: vec![left, right] };
        let sel = PixelRect { x: 1, y: 0, w: 3, h: 2 };
        let mut rgb = [99; 18];
        let mut rgba = [99; 24];
        cap.copy_rect_to_rgb24(sel, &mut rgb);
        cap.copy_rect_to_rgba(sel, &mut rgba);
        assert_eq!(rgb, [1, 2, 3, 5, 6, 7, 99, 99, 99, 8, 9, 10, 17, 18, 19, 20, 21, 22]);
        assert_eq!(rgba, [
            1, 2, 3, 255, 5, 6, 7, 255, 99, 99, 99, 99,
            8, 9, 10, 255, 17, 18, 19, 255, 20, 21, 22, 255,
        ]);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_gdi_monitor_enumeration_and_dibits_roundtrip() {
        #[link(name = "gdi32")]
        unsafe extern "system" {
            fn SetPixel(hdc: isize, x: i32, y: i32, color: u32) -> u32;
        }

        let metas = platform::enumerate_monitors().expect("Monitor enumeration should succeed");
        assert!(!metas.is_empty());
        for m in &metas {
            assert!(m.width > 0 && m.height > 0);
        }

        let (hdc_screen, hdc_mem) =
            platform::open_screen_and_mem_dc().expect("Open DCs should succeed");
        let h_bitmap = platform::create_compatible_bitmap_guard(hdc_screen.hdc, 4, 4)
            .expect("CreateCompatibleBitmap should succeed");

        unsafe {
            let old = platform::select_object(hdc_mem.0, h_bitmap.0);
            // COLORREF is 0x00BBGGRR: RGB(0x12, 0x34, 0x56) = 0x00563412
            SetPixel(hdc_mem.0, 0, 0, 0x0056_3412);
            // RGB(0xAB, 0xCD, 0xEF) = 0x00EFCDAB
            SetPixel(hdc_mem.0, 3, 2, 0x00EF_CDAB);
            platform::select_object(hdc_mem.0, old);
        }

        let pixels = platform::read_bitmap_top_down_xrgb(hdc_mem.0, h_bitmap.0, 4, 4)
            .expect("GetDIBits top-down read should succeed");
        assert_eq!(pixels.len(), 16);
        assert_eq!(pixels[0] & 0x00FF_FFFF, 0x0012_3456);
        assert_eq!(pixels[2 * 4 + 3] & 0x00FF_FFFF, 0x00AB_CDEF);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_gdi_capture_virtual_desktop_succeeds() {
        match capture_virtual_desktop() {
            Ok(cap) => {
                assert!(cap.width > 0 && cap.height > 0);
                assert!(!cap.monitors.is_empty());
                for mon in &cap.monitors {
                    assert!(mon.bounds.w > 0 && mon.bounds.h > 0);
                    assert_eq!(
                        mon.pixels_xrgb.len(),
                        (mon.bounds.w as usize) * (mon.bounds.h as usize)
                    );
                }
            }
            // Non-interactive / headless sessions cannot BitBlt the desktop (ERROR_INVALID_HANDLE).
            Err(e) if e.contains("err 6") => {}
            Err(e) => panic!("Win32 GDI capture failed unexpectedly: {e}"),
        }
    }
}

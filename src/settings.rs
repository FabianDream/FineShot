use std::num::NonZeroU32;
use std::sync::Arc;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use softbuffer::{Context, Surface};
use tiny_skia::{FillRule, FilterQuality, PathBuilder, Pixmap, PixmapPaint, Transform};
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{CursorIcon, Icon, Theme, Window, WindowId};

use crate::color_picker::{
    ColorPickerState, PICKER_H, PICKER_W, PickerClick, PickerDrag, PickerHover,
    draw_color_picker_button,
};
use crate::config::{
    AppConfig, BORDER_COLOR_PRESETS, SaveFormat, UiFont, format_hex_rgb, format_hotkey_label,
    parse_hex_rgb, winit_keycode_to_hotkey_code,
};
use crate::tools::PixelRect;
use crate::ui::{
    blit_pixmap, draw_rounded_rect, draw_text, fill_solid_rect, measure_text, paint_rgba,
    stroke_rounded_rect,
};

const LOGICAL_W: u32 = 504;
const LOGICAL_H: u32 = 600;
const VERSION_LABEL: &str = concat!("v", env!("CARGO_PKG_VERSION"));
const PICKER_X: i32 = 220;
const PICKER_Y: i32 = 198;
const PICKER_RECT: PixelRect = PixelRect {
    x: PICKER_X,
    y: PICKER_Y,
    w: PICKER_W,
    h: PICKER_H,
};

pub enum SettingsAction {
    None,
    ApplyHotkey(HotKey),
    SelectFormat(SaveFormat),
    SelectFont(UiFont),
    PreviewBorderColor([u8; 3]),
    SelectBorderColor([u8; 3]),
    ToggleAutostart(bool),
    CheckUpdates,
    TakeScreenshot,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsHit {
    RecordHotkey,
    ResetHotkey,
    Format(SaveFormat),
    Font(UiFont),
    BorderPreset(usize),
    BorderColorPicker,
    BorderHexInput,
    ToggleAutostart,
    CheckUpdates,
    TakeScreenshot,
    Close,
}

struct HitItem {
    rect: PixelRect,
    hit: SettingsHit,
}

// Hover and picker repaints greatly outnumber shortcut changes. Cache only the
// current binding, not the transient keyboard state while recording.
#[derive(Default)]
struct HotkeyLabel {
    binding: String,
    text: String,
}

impl HotkeyLabel {
    fn display(&mut self, config: &AppConfig, recording: bool, mods: ModifiersState) -> &str {
        if recording {
            return match (mods.control_key(), mods.shift_key(), mods.alt_key()) {
                (false, false, false) => "Press any key...",
                (true, false, false) => "Ctrl + ...",
                (false, true, false) => "Shift + ...",
                (false, false, true) => "Alt + ...",
                (true, true, false) => "Ctrl + Shift + ...",
                (true, false, true) => "Ctrl + Alt + ...",
                (false, true, true) => "Shift + Alt + ...",
                (true, true, true) => "Ctrl + Shift + Alt + ...",
            };
        }
        if self.text.is_empty() || self.binding != config.hotkey {
            self.binding.clone_from(&config.hotkey);
            self.text = format_hotkey_label(config.parsed_hotkey());
        }
        &self.text
    }
}

/// Lightweight native Settings window rendered via `softbuffer` + `tiny-skia`.
pub struct SettingsWindow {
    window: Arc<Window>,
    surface: Surface<Arc<Window>, Arc<Window>>,
    recording: bool,
    editing_hex: bool,
    hex_select_all: bool,
    // A draft only while editing. Outside the field we draw the live config colour.
    hex_input: String,
    picker_open: bool,
    color_picker: ColorPickerState,
    picker_hover: PickerHover,
    modifiers: ModifiersState,
    hotkey_label: HotkeyLabel,
    autostart: bool,
    mouse_logical: (i32, i32),
    hover: Option<SettingsHit>,
    current_cursor: CursorIcon,
    buttons: Vec<HitItem>,
    logical_pix: Pixmap,
    scaled_pix: Option<Pixmap>,
    ui_dirty: bool,
    last_phys: (u32, u32),
    status_msg: String,
    status_ok: bool,
}

fn hex_digits_from_rgb(rgb: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

fn preview_picker_drag(picker: &mut ColorPickerState, x: i32, y: i32) -> SettingsAction {
    // Many physical mouse positions map to the same clamped slider position.
    // Compare HSV, not RGB: the hue thumb still moves when the colour is black.
    let before = (picker.hue, picker.sat, picker.val);
    match picker.handle_move(x, y) {
        Some(rgb) if (picker.hue, picker.sat, picker.val) != before => {
            SettingsAction::PreviewBorderColor(rgb)
        }
        _ => SettingsAction::None,
    }
}

impl SettingsWindow {
    pub fn create(
        event_loop: &ActiveEventLoop,
        config: &AppConfig,
        hotkey_ok: bool,
        hotkey_err: Option<&str>,
        autostart: bool,
    ) -> Result<Self, String> {
        let icon_rgba = crate::ui::render_app_icon_rgba(32);
        let window_icon = Icon::from_rgba(icon_rgba, 32, 32).ok();

        #[allow(unused_mut)]
        let mut attrs = Window::default_attributes()
            .with_title("FineShot Settings")
            .with_inner_size(LogicalSize::new(LOGICAL_W as f64, LOGICAL_H as f64))
            .with_theme(Some(Theme::Dark))
            .with_window_icon(window_icon)
            .with_resizable(false)
            .with_visible(false);

        #[cfg(target_os = "windows")]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs = attrs.with_drag_and_drop(false);
        }

        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| format!("Failed to create settings window: {e}"))?,
        );

        let context = Context::new(window.clone())
            .map_err(|e| format!("Failed to create softbuffer context: {e}"))?;
        let mut surface = Surface::new(&context, window.clone())
            .map_err(|e| format!("Failed to create softbuffer surface: {e}"))?;

        let size = window.inner_size();
        if let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
            let _ = surface.resize(w, h);
        }

        let (status_msg, status_ok) = if hotkey_ok {
            ("Global shortcut active".to_string(), true)
        } else {
            (
                hotkey_err
                    .unwrap_or("Shortcut unavailable - click Change to pick another")
                    .to_string(),
                false,
            )
        };

        let mut win = Self {
            window,
            surface,
            recording: false,
            editing_hex: false,
            hex_select_all: false,
            hex_input: String::new(),
            picker_open: false,
            color_picker: ColorPickerState::from_rgb(config.border_color),
            picker_hover: PickerHover::None,
            modifiers: ModifiersState::empty(),
            hotkey_label: HotkeyLabel::default(),
            autostart,
            mouse_logical: (0, 0),
            hover: None,
            current_cursor: CursorIcon::Default,
            buttons: Vec::with_capacity(32),
            logical_pix: Pixmap::new(LOGICAL_W, LOGICAL_H).unwrap(),
            scaled_pix: None,
            ui_dirty: true,
            last_phys: (0, 0),
            status_msg,
            status_ok,
        };
        win.render(config);
        win.window.set_visible(true);
        win.window.focus_window();
        Ok(win)
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    pub fn focus(&self) {
        self.window.focus_window();
    }

    pub fn set_autostart(&mut self, enabled: bool) {
        self.autostart = enabled;
        self.ui_dirty = true;
        self.window.request_redraw();
    }

    pub fn set_status(&mut self, ok: bool, msg: impl Into<String>) {
        self.status_ok = ok;
        self.status_msg = msg.into();
        self.recording = false;
        self.ui_dirty = true;
        self.window.request_redraw();
    }

    pub fn mark_dirty_and_redraw(&mut self) {
        self.ui_dirty = true;
        self.window.request_redraw();
    }

    pub fn handle_event(&mut self, event: WindowEvent, config: &AppConfig) -> SettingsAction {
        match event {
            WindowEvent::CloseRequested => SettingsAction::Close,
            WindowEvent::Resized(size) => {
                if let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                {
                    let _ = self.surface.resize(w, h);
                    self.ui_dirty = true;
                    self.window.request_redraw();
                }
                SettingsAction::None
            }
            WindowEvent::RedrawRequested => {
                self.render(config);
                SettingsAction::None
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.modifiers = mods.state();
                if self.recording {
                    self.ui_dirty = true;
                    self.window.request_redraw();
                }
                SettingsAction::None
            }
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.window.scale_factor();
                let lx = (position.x / scale).round() as i32;
                let ly = (position.y / scale).round() as i32;
                self.mouse_logical = (lx, ly);

                if self.color_picker.drag != PickerDrag::None {
                    // The action handler updates the config and requests the repaint.
                    return preview_picker_drag(
                        &mut self.color_picker,
                        lx - PICKER_X,
                        ly - PICKER_Y,
                    );
                }

                if self.picker_open && PICKER_RECT.contains(lx, ly) {
                    let prev_ph = self.picker_hover;
                    let prev_hover = self.hover;
                    self.picker_hover =
                        ColorPickerState::hover_at(lx - PICKER_X, ly - PICKER_Y, false);
                    self.hover = None;
                    let target_cursor = match self.picker_hover {
                        PickerHover::Sv | PickerHover::Hue => CursorIcon::Crosshair,
                        PickerHover::Done | PickerHover::Eyedropper => CursorIcon::Pointer,
                        PickerHover::None => CursorIcon::Default,
                    };
                    if self.current_cursor != target_cursor {
                        self.current_cursor = target_cursor;
                        self.window.set_cursor(target_cursor);
                    }
                    if prev_ph != self.picker_hover || prev_hover.is_some() {
                        self.ui_dirty = true;
                        self.window.request_redraw();
                    }
                    return SettingsAction::None;
                }

                let prev_ph = self.picker_hover;
                self.picker_hover = PickerHover::None;
                let prev = self.hover;
                self.hover = self
                    .buttons
                    .iter()
                    .find(|b| b.rect.contains(lx, ly))
                    .map(|b| b.hit);
                let target_cursor = match self.hover {
                    Some(SettingsHit::BorderHexInput) => CursorIcon::Text,
                    Some(_) => CursorIcon::Pointer,
                    None => CursorIcon::Default,
                };
                if self.current_cursor != target_cursor {
                    self.current_cursor = target_cursor;
                    self.window.set_cursor(target_cursor);
                }
                if prev != self.hover || prev_ph != self.picker_hover {
                    self.ui_dirty = true;
                    self.window.request_redraw();
                }
                SettingsAction::None
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if self.color_picker.handle_release() {
                    self.ui_dirty = true;
                    self.window.request_redraw();
                    return SettingsAction::SelectBorderColor(config.border_color);
                }
                SettingsAction::None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (lx, ly) = self.mouse_logical;
                if self.picker_open {
                    match self
                        .color_picker
                        .handle_press(lx - PICKER_X, ly - PICKER_Y, false)
                    {
                        PickerClick::ColorChanged(rgb) => {
                            return SettingsAction::PreviewBorderColor(rgb);
                        }
                        PickerClick::Done | PickerClick::Outside => {
                            self.picker_open = false;
                            self.picker_hover = PickerHover::None;
                            self.ui_dirty = true;
                            self.window.request_redraw();
                            return SettingsAction::SelectBorderColor(config.border_color);
                        }
                        PickerClick::Inside | PickerClick::Eyedropper => {
                            return SettingsAction::None;
                        }
                    }
                }
                let hit = self
                    .buttons
                    .iter()
                    .find(|b| b.rect.contains(lx, ly))
                    .map(|b| b.hit);
                match hit {
                    Some(SettingsHit::RecordHotkey) => {
                        self.editing_hex = false;
                        self.hex_select_all = false;
                        self.recording = !self.recording;
                        self.ui_dirty = true;
                        self.window.request_redraw();
                        SettingsAction::None
                    }
                    Some(SettingsHit::ResetHotkey) => {
                        self.editing_hex = false;
                        self.hex_select_all = false;
                        self.recording = false;
                        self.ui_dirty = true;
                        SettingsAction::ApplyHotkey(HotKey::new(None, Code::PrintScreen))
                    }
                    Some(SettingsHit::Format(fmt)) => {
                        self.editing_hex = false;
                        self.hex_select_all = false;
                        self.recording = false;
                        self.ui_dirty = true;
                        SettingsAction::SelectFormat(fmt)
                    }
                    Some(SettingsHit::Font(font)) => {
                        self.editing_hex = false;
                        self.hex_select_all = false;
                        self.recording = false;
                        self.ui_dirty = true;
                        SettingsAction::SelectFont(font)
                    }
                    Some(SettingsHit::BorderPreset(idx)) => {
                        self.editing_hex = false;
                        self.hex_select_all = false;
                        self.recording = false;
                        let rgb = BORDER_COLOR_PRESETS[idx].rgb;
                        self.color_picker.sync_from_rgb(rgb);
                        self.ui_dirty = true;
                        SettingsAction::SelectBorderColor(rgb)
                    }
                    Some(SettingsHit::BorderColorPicker) => {
                        self.editing_hex = false;
                        self.hex_select_all = false;
                        self.recording = false;
                        self.color_picker.sync_from_rgb(config.border_color);
                        self.picker_open = !self.picker_open;
                        self.ui_dirty = true;
                        self.window.request_redraw();
                        SettingsAction::None
                    }
                    Some(SettingsHit::BorderHexInput) => {
                        self.recording = false;
                        self.editing_hex = true;
                        self.hex_select_all = true;
                        self.hex_input = hex_digits_from_rgb(config.border_color);
                        self.ui_dirty = true;
                        self.window.request_redraw();
                        SettingsAction::None
                    }
                    Some(SettingsHit::ToggleAutostart) => {
                        self.editing_hex = false;
                        self.hex_select_all = false;
                        self.recording = false;
                        self.ui_dirty = true;
                        SettingsAction::ToggleAutostart(!self.autostart)
                    }
                    Some(SettingsHit::CheckUpdates) => {
                        self.editing_hex = false;
                        self.hex_select_all = false;
                        self.recording = false;
                        SettingsAction::CheckUpdates
                    }
                    Some(SettingsHit::TakeScreenshot) => {
                        self.editing_hex = false;
                        self.hex_select_all = false;
                        self.recording = false;
                        SettingsAction::TakeScreenshot
                    }
                    Some(SettingsHit::Close) => {
                        self.editing_hex = false;
                        self.hex_select_all = false;
                        self.recording = false;
                        SettingsAction::Close
                    }
                    None => {
                        if self.recording {
                            self.recording = false;
                            self.ui_dirty = true;
                            self.window.request_redraw();
                        }
                        if self.editing_hex {
                            self.editing_hex = false;
                            self.hex_select_all = false;
                            self.ui_dirty = true;
                            if let Some(rgb) = parse_hex_rgb(&self.hex_input) {
                                self.color_picker.sync_from_rgb(rgb);
                                return SettingsAction::SelectBorderColor(rgb);
                            }
                            self.window.request_redraw();
                        }
                        SettingsAction::None
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if self.picker_open {
                    if matches!(
                        event.logical_key,
                        Key::Named(NamedKey::Escape) | Key::Named(NamedKey::Enter)
                    ) {
                        self.picker_open = false;
                        self.color_picker.drag = PickerDrag::None;
                        self.picker_hover = PickerHover::None;
                        self.ui_dirty = true;
                        self.window.request_redraw();
                        return SettingsAction::SelectBorderColor(config.border_color);
                    }
                    return SettingsAction::None;
                }
                if self.editing_hex {
                    if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                        self.editing_hex = false;
                        self.hex_select_all = false;
                        self.ui_dirty = true;
                        self.window.request_redraw();
                        return SettingsAction::None;
                    }
                    if matches!(event.logical_key, Key::Named(NamedKey::Enter)) {
                        if let Some(rgb) = parse_hex_rgb(&self.hex_input) {
                            self.editing_hex = false;
                            self.hex_select_all = false;
                            self.color_picker.sync_from_rgb(rgb);
                            self.ui_dirty = true;
                            return SettingsAction::SelectBorderColor(rgb);
                        }
                        self.set_status(false, "Enter 6 hex digits (e.g. #38BDF8)");
                        return SettingsAction::None;
                    }
                    if matches!(event.logical_key, Key::Named(NamedKey::Backspace)) {
                        if self.hex_select_all {
                            self.hex_input.clear();
                        } else {
                            self.hex_input.pop();
                        }
                        self.hex_select_all = false;
                        self.ui_dirty = true;
                        self.window.request_redraw();
                        return SettingsAction::None;
                    }
                    if !self.modifiers.control_key()
                        && !self.modifiers.alt_key()
                        && let Key::Character(ref s) = event.logical_key
                    {
                        let mut changed = false;
                        for ch in s.chars().filter(|c| c.is_ascii_hexdigit()) {
                            if self.hex_select_all {
                                self.hex_input.clear();
                                self.hex_select_all = false;
                            }
                            if self.hex_input.len() < 6 {
                                self.hex_input.push(ch.to_ascii_uppercase());
                                changed = true;
                            }
                        }
                        if changed {
                            self.ui_dirty = true;
                            self.window.request_redraw();
                        }
                    }
                    return SettingsAction::None;
                }
                if !self.recording {
                    if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                        return SettingsAction::Close;
                    }
                    return SettingsAction::None;
                }
                if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                    self.recording = false;
                    self.ui_dirty = true;
                    self.window.request_redraw();
                    return SettingsAction::None;
                }
                if let PhysicalKey::Code(key_code) = event.physical_key
                    && let Some(hk_code) = winit_keycode_to_hotkey_code(key_code)
                {
                    let mut mods = Modifiers::empty();
                    if self.modifiers.control_key() {
                        mods |= Modifiers::CONTROL;
                    }
                    if self.modifiers.shift_key() {
                        mods |= Modifiers::SHIFT;
                    }
                    if self.modifiers.alt_key() {
                        mods |= Modifiers::ALT;
                    }
                    if self.modifiers.super_key() {
                        mods |= Modifiers::META;
                    }
                    let hk = HotKey::new(
                        if mods.is_empty() { None } else { Some(mods) },
                        hk_code,
                    );
                    self.recording = false;
                    return SettingsAction::ApplyHotkey(hk);
                }
                SettingsAction::None
            }
            _ => SettingsAction::None,
        }
    }

    fn render(&mut self, config: &AppConfig) {
        let phys = self.window.inner_size();
        if phys.width == 0 || phys.height == 0 {
            return;
        }

        if self.ui_dirty || self.last_phys != (phys.width, phys.height) {
            if self.logical_pix.width() != LOGICAL_W || self.logical_pix.height() != LOGICAL_H {
                self.logical_pix = Pixmap::new(LOGICAL_W, LOGICAL_H).unwrap();
            }
            paint_settings_ui(
                &mut self.logical_pix,
                &mut self.buttons,
                config,
                self.recording,
                self.editing_hex,
                self.hex_select_all,
                &self.hex_input,
                self.hotkey_label
                    .display(config, self.recording, self.modifiers),
                self.autostart,
                self.hover,
                self.picker_open,
                &mut self.color_picker,
                self.picker_hover,
                &self.status_msg,
                self.status_ok,
            );

            // Scale to physical DPI only when UI is dirty or size changed, reusing scaled_pix
            if phys.width != LOGICAL_W || phys.height != LOGICAL_H {
                let needs_new = !matches!(&self.scaled_pix, Some(s) if s.width() == phys.width && s.height() == phys.height);
                if needs_new {
                    self.scaled_pix = Some(Pixmap::new(phys.width, phys.height).unwrap());
                }
                let scaled = self.scaled_pix.as_mut().unwrap();
                let sx = phys.width as f32 / LOGICAL_W as f32;
                let sy = phys.height as f32 / LOGICAL_H as f32;
                let paint = PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                };
                scaled.draw_pixmap(
                    0,
                    0,
                    self.logical_pix.as_ref(),
                    &paint,
                    Transform::from_scale(sx, sy),
                    None,
                );
            } else {
                self.scaled_pix = None;
            }
            self.ui_dirty = false;
            self.last_phys = (phys.width, phys.height);
        }

        let src_pix = if phys.width == LOGICAL_W && phys.height == LOGICAL_H {
            &self.logical_pix
        } else {
            self.scaled_pix.as_ref().unwrap_or(&self.logical_pix)
        };

        if let Ok(mut buffer) = self.surface.buffer_mut() {
            let pw = phys.width as i32;
            let ph = phys.height as i32;
            blit_pixmap(&mut buffer, pw, ph, src_pix, 0, 0);
            let _ = buffer.present();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_settings_ui(
    pix: &mut Pixmap,
    buttons: &mut Vec<HitItem>,
    config: &AppConfig,
    recording: bool,
    editing_hex: bool,
    hex_select_all: bool,
    hex_input: &str,
    hotkey_text: &str,
    autostart: bool,
    hover: Option<SettingsHit>,
    picker_open: bool,
    color_picker: &mut ColorPickerState,
    picker_hover: PickerHover,
    status_msg: &str,
    status_ok: bool,
) {
    buttons.clear();

    const MARGIN: i32 = 24;
    const CARD_W: i32 = LOGICAL_W as i32 - MARGIN * 2; // 456
    const PAD: i32 = 16;
    const INNER_X: i32 = MARGIN + PAD; // 40
    const INNER_W: i32 = CARD_W - PAD * 2; // 424
    const INNER_R: i32 = INNER_X + INNER_W; // 464

    let font = config.font;
    let border_rgb = config.border_color;

    // Window background
    fill_solid_rect(pix, 0.0, 0.0, LOGICAL_W as f32, LOGICAL_H as f32, [18, 20, 25, 255]);

    // Header
    draw_text(pix, font, "FineShot Settings", MARGIN, 14, 2, [248, 250, 252, 255]);
    let (ver_w, _) = measure_text(font, VERSION_LABEL, 1);
    draw_text(
        pix,
        font,
        VERSION_LABEL,
        MARGIN + CARD_W - ver_w,
        18,
        1,
        [100, 116, 139, 255],
    );
    draw_text(
        pix,
        font,
        "Configure shortcut, format, look & startup",
        MARGIN,
        35,
        1,
        [148, 163, 184, 255],
    );

    // Card 1: Screenshot Hotkey (y = 54..146, h = 92)
    draw_card(pix, MARGIN, 54, CARD_W, 92, border_rgb);
    draw_text(pix, font, "SCREENSHOT HOTKEY", INNER_X, 66, 1, [148, 163, 184, 255]);

    let hk_btn_h = 34;
    let box_rect = PixelRect {
        x: INNER_X,
        y: 84,
        w: 232,
        h: hk_btn_h,
    };
    let box_border = if recording {
        [56, 189, 248, 255]
    } else {
        [63, 68, 81, 255]
    };
    draw_rounded_rect(
        pix,
        box_rect.x as f32,
        box_rect.y as f32,
        box_rect.w as f32,
        box_rect.h as f32,
        7.0,
        [20, 22, 27, 255],
    );
    stroke_rounded_rect(
        pix,
        box_rect.x as f32,
        box_rect.y as f32,
        box_rect.w as f32,
        box_rect.h as f32,
        7.0,
        box_border,
        1.5,
    );

    let text_col = if recording {
        [56, 189, 248, 255]
    } else {
        [248, 250, 252, 255]
    };
    let (_, hth) = measure_text(font, hotkey_text, 2);
    draw_text(
        pix,
        font,
        hotkey_text,
        INNER_X + 12,
        box_rect.y + (box_rect.h - hth) / 2,
        2,
        text_col,
    );

    // Change / Cancel button (x = 280, w = 96)
    let rec_rect = PixelRect {
        x: INNER_X + 240,
        y: 84,
        w: 96,
        h: hk_btn_h,
    };
    let rec_bg = if recording {
        [14, 165, 233, 255]
    } else if hover == Some(SettingsHit::RecordHotkey) {
        [59, 130, 246, 255]
    } else {
        [37, 99, 235, 255]
    };
    let rec_label = if recording { "Cancel" } else { "Change" };
    draw_button(pix, font, rec_rect, rec_bg, None, rec_label, [255, 255, 255, 255]);
    buttons.push(HitItem {
        rect: rec_rect,
        hit: SettingsHit::RecordHotkey,
    });

    // Reset button (x = 384, w = 80 -> right edge 464)
    let rst_rect = PixelRect {
        x: INNER_X + 344,
        y: 84,
        w: 80,
        h: hk_btn_h,
    };
    let rst_bg = if hover == Some(SettingsHit::ResetHotkey) {
        [63, 68, 81, 255]
    } else {
        [43, 47, 56, 255]
    };
    draw_button(
        pix,
        font,
        rst_rect,
        rst_bg,
        Some([63, 68, 81, 255]),
        "Reset",
        [226, 232, 240, 255],
    );
    buttons.push(HitItem {
        rect: rst_rect,
        hit: SettingsHit::ResetHotkey,
    });

    // Status dot + text
    let status_col = if status_ok {
        [74, 222, 128, 255]
    } else {
        [251, 191, 36, 255]
    };
    let (_, sth) = measure_text(font, status_msg, 1);
    let dot_cy = 125.0 + sth as f32 * 0.5;
    if let Some(dot) = PathBuilder::from_circle((INNER_X + 4) as f32, dot_cy, 3.5) {
        pix.fill_path(
            &dot,
            &paint_rgba(status_col),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    draw_text(pix, font, status_msg, INNER_X + 14, 125, 1, status_col);

    // Card 2: Default Save Format (y = 154..264, h = 110)
    draw_card(pix, MARGIN, 154, CARD_W, 110, border_rgb);
    draw_text(pix, font, "DEFAULT SAVE FORMAT", INNER_X, 166, 1, [148, 163, 184, 255]);
    let fmt_hint = "All 8 stay in Save As";
    let (fmt_hint_w, _) = measure_text(font, fmt_hint, 1);
    draw_text(
        pix,
        font,
        fmt_hint,
        INNER_R - fmt_hint_w,
        166,
        1,
        [100, 116, 139, 255],
    );

    let cols = 4;
    let chip_w = 100; // 4 * 100 + 3 * 8 = 424
    let chip_h = 32;
    let gap_x = 8;
    let gap_y = 6;
    let fmt_y0 = 184;

    for (i, &fmt) in SaveFormat::ALL.iter().enumerate() {
        let col_idx = (i % cols) as i32;
        let row_idx = (i / cols) as i32;
        let rc = PixelRect {
            x: INNER_X + col_idx * (chip_w + gap_x),
            y: fmt_y0 + row_idx * (chip_h + gap_y),
            w: chip_w,
            h: chip_h,
        };
        let selected = config.default_format == fmt;
        let hovered = hover == Some(SettingsHit::Format(fmt));
        draw_option_pill(pix, font, rc, selected, hovered, fmt.short_label());
        buttons.push(HitItem {
            rect: rc,
            hit: SettingsHit::Format(fmt),
        });
    }

    // Card 3: Appearance — Font & Border Colour (y = 272..448, h = 176)
    draw_card(pix, MARGIN, 272, CARD_W, 176, border_rgb);
    draw_text(pix, font, "FONT", INNER_X, 283, 1, [148, 163, 184, 255]);
    let font_hint = "Settings & overlay";
    let (font_hint_w, _) = measure_text(font, font_hint, 1);
    draw_text(
        pix,
        font,
        font_hint,
        INNER_R - font_hint_w,
        283,
        1,
        [100, 116, 139, 255],
    );

    let font_cols = 3;
    let font_w = 136; // 3 * 136 + 2 * 8 = 424
    let font_h = 30;
    let font_gap_x = 8;
    let font_gap_y = 6;
    let font_y0 = 302;

    for (i, &ui_font) in UiFont::ALL.iter().enumerate() {
        let col_idx = (i % font_cols) as i32;
        let row_idx = (i / font_cols) as i32;
        let rc = PixelRect {
            x: INNER_X + col_idx * (font_w + font_gap_x),
            y: font_y0 + row_idx * (font_h + font_gap_y),
            w: font_w,
            h: font_h,
        };
        let selected = config.font == ui_font;
        let hovered = hover == Some(SettingsHit::Font(ui_font));
        draw_option_pill(pix, ui_font, rc, selected, hovered, ui_font.label());
        buttons.push(HitItem {
            rect: rc,
            hit: SettingsHit::Font(ui_font),
        });
    }

    fill_solid_rect(pix, INNER_X as f32, 377.0, INNER_W as f32, 1.0, [46, 51, 62, 255]);

    draw_text(pix, font, "BORDER COLOUR", INNER_X, 385, 1, [148, 163, 184, 255]);
    let border_hint = "Selection & UI";
    let (border_hint_w, _) = measure_text(font, border_hint, 1);
    draw_text(
        pix,
        font,
        border_hint,
        INNER_R - border_hint_w,
        385,
        1,
        [100, 116, 139, 255],
    );

    for (i, preset) in BORDER_COLOR_PRESETS.iter().enumerate() {
        let hit_rc = PixelRect {
            x: INNER_X + i as i32 * 25,
            y: 404,
            w: 24,
            h: 32,
        };
        let cx = hit_rc.x as f32 + 12.0;
        let cy = 420.0;
        let selected = config.border_color == preset.rgb;
        let hovered = hover == Some(SettingsHit::BorderPreset(i));

        if selected {
            if let Some(ring) = PathBuilder::from_circle(cx, cy, 11.5) {
                pix.fill_path(
                    &ring,
                    &paint_rgba([255, 255, 255, 255]),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            if let Some(inner_ring) = PathBuilder::from_circle(cx, cy, 9.8) {
                pix.fill_path(
                    &inner_ring,
                    &paint_rgba([28, 31, 38, 255]),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        } else if hovered
            && let Some(ring) = PathBuilder::from_circle(cx, cy, 10.8)
        {
            pix.fill_path(
                &ring,
                &paint_rgba([161, 161, 170, 220]),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }

        if let Some(fill) = PathBuilder::from_circle(cx, cy, 8.3) {
            pix.fill_path(
                &fill,
                &paint_rgba([preset.rgb[0], preset.rgb[1], preset.rgb[2], 255]),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }

        buttons.push(HitItem {
            rect: hit_rc,
            hit: SettingsHit::BorderPreset(i),
        });
    }

    let picker_btn_rc = PixelRect {
        x: INNER_X + 230,
        y: 404,
        w: 28,
        h: 32,
    };
    let custom_active = !BORDER_COLOR_PRESETS
        .iter()
        .any(|p| p.rgb == config.border_color);
    draw_color_picker_button(
        pix,
        picker_btn_rc.x as f32 + 14.0,
        420.0,
        9.6,
        config.border_color,
        [28, 31, 38, 255],
        picker_open || custom_active,
        hover == Some(SettingsHit::BorderColorPicker),
    );
    buttons.push(HitItem {
        rect: picker_btn_rc,
        hit: SettingsHit::BorderColorPicker,
    });

    let hex_rect = PixelRect {
        x: INNER_X + 266,
        y: 404,
        w: 158,
        h: 32,
    };
    let hex_border = if editing_hex {
        [border_rgb[0], border_rgb[1], border_rgb[2], 255]
    } else if hover == Some(SettingsHit::BorderHexInput) {
        [100, 116, 139, 255]
    } else {
        [63, 68, 81, 255]
    };
    let hex_border_w = if editing_hex { 1.5 } else { 1.0 };
    draw_rounded_rect(
        pix,
        hex_rect.x as f32,
        hex_rect.y as f32,
        hex_rect.w as f32,
        hex_rect.h as f32,
        7.0,
        [20, 22, 27, 255],
    );
    stroke_rounded_rect(
        pix,
        hex_rect.x as f32 + 0.5,
        hex_rect.y as f32 + 0.5,
        hex_rect.w as f32 - 1.0,
        hex_rect.h as f32 - 1.0,
        7.0,
        hex_border,
        hex_border_w,
    );

    let preview_rgb = if editing_hex {
        parse_hex_rgb(hex_input).unwrap_or(border_rgb)
    } else {
        border_rgb
    };
    draw_rounded_rect(
        pix,
        (hex_rect.x + 9) as f32,
        (hex_rect.y + 9) as f32,
        14.0,
        14.0,
        3.0,
        [preview_rgb[0], preview_rgb[1], preview_rgb[2], 255],
    );
    stroke_rounded_rect(
        pix,
        (hex_rect.x + 9) as f32,
        (hex_rect.y + 9) as f32,
        14.0,
        14.0,
        3.0,
        [71, 85, 105, 200],
        1.0,
    );

    let hex_display = if editing_hex {
        if hex_input.len() < 6 {
            format!("#{hex_input}_")
        } else {
            format!("#{hex_input}")
        }
    } else {
        format_hex_rgb(border_rgb)
    };
    let (hex_tw, hex_th) = measure_text(font, &hex_display, 2);
    if editing_hex && hex_select_all {
        draw_rounded_rect(
            pix,
            (hex_rect.x + 28) as f32,
            (hex_rect.y + 5) as f32,
            (hex_tw + 4).min(hex_rect.w - 34) as f32,
            (hex_rect.h - 10) as f32,
            3.0,
            [37, 99, 235, 130],
        );
    }
    let hex_fg = if editing_hex {
        [248, 250, 252, 255]
    } else {
        [226, 232, 240, 255]
    };
    draw_text(
        pix,
        font,
        &hex_display,
        hex_rect.x + 30,
        hex_rect.y + (hex_rect.h - hex_th) / 2,
        2,
        hex_fg,
    );
    buttons.push(HitItem {
        rect: hex_rect,
        hit: SettingsHit::BorderHexInput,
    });

    // Card 4: Windows Startup (y = 456..534, h = 78)
    draw_card(pix, MARGIN, 456, CARD_W, 78, border_rgb);
    draw_text(pix, font, "WINDOWS STARTUP", INNER_X, 467, 1, [148, 163, 184, 255]);
    let startup_hint = "Run in tray at sign-in";
    let (startup_hint_w, _) = measure_text(font, startup_hint, 1);
    draw_text(
        pix,
        font,
        startup_hint,
        INNER_R - startup_hint_w,
        467,
        1,
        [100, 116, 139, 255],
    );

    let startup_h = 34;
    let (_, st_th) = measure_text(font, "Start with Windows", 2);
    draw_text(
        pix,
        font,
        "Start with Windows",
        INNER_X,
        488 + (startup_h - st_th) / 2,
        2,
        [226, 232, 240, 255],
    );

    let startup_rect = PixelRect {
        x: INNER_R - 120,
        y: 488,
        w: 120,
        h: startup_h,
    };
    let startup_hovered = hover == Some(SettingsHit::ToggleAutostart);
    let startup_label = if autostart { "Enabled" } else { "Disabled" };
    draw_option_pill(pix, font, startup_rect, autostart, startup_hovered, startup_label);
    buttons.push(HitItem {
        rect: startup_rect,
        hit: SettingsHit::ToggleAutostart,
    });

    // Footer (y = 548..584) flush with card margins
    let shot_rect = PixelRect {
        x: MARGIN,
        y: 548,
        w: 200,
        h: 36,
    };
    let shot_bg = if hover == Some(SettingsHit::TakeScreenshot) {
        [22, 163, 74, 255]
    } else {
        [34, 197, 94, 245]
    };
    draw_button(
        pix,
        font,
        shot_rect,
        shot_bg,
        None,
        "Take Screenshot",
        [255, 255, 255, 255],
    );
    buttons.push(HitItem {
        rect: shot_rect,
        hit: SettingsHit::TakeScreenshot,
    });

    let upd_rect = PixelRect {
        x: MARGIN + 208,
        y: 548,
        w: 120,
        h: 36,
    };
    let upd_bg = if hover == Some(SettingsHit::CheckUpdates) {
        [63, 68, 81, 255]
    } else {
        [43, 47, 56, 255]
    };
    draw_button(
        pix,
        font,
        upd_rect,
        upd_bg,
        Some([63, 68, 81, 255]),
        "Updates",
        [226, 232, 240, 255],
    );
    buttons.push(HitItem {
        rect: upd_rect,
        hit: SettingsHit::CheckUpdates,
    });

    let done_rect = PixelRect {
        x: MARGIN + CARD_W - 120,
        y: 548,
        w: 120,
        h: 36,
    };
    let done_bg = if hover == Some(SettingsHit::Close) {
        [63, 68, 81, 255]
    } else {
        [43, 47, 56, 255]
    };
    draw_button(
        pix,
        font,
        done_rect,
        done_bg,
        Some([63, 68, 81, 255]),
        "Done",
        [241, 245, 249, 255],
    );
    buttons.push(HitItem {
        rect: done_rect,
        hit: SettingsHit::Close,
    });

    if picker_open {
        draw_rounded_rect(
            pix,
            (PICKER_X + 2) as f32,
            (PICKER_Y + 4) as f32,
            PICKER_W as f32,
            PICKER_H as f32,
            10.0,
            [0, 0, 0, 110],
        );
        color_picker.render_into(
            pix,
            PICKER_X,
            PICKER_Y,
            font,
            border_rgb,
            picker_hover,
            false,
        );
    }
}

fn draw_card(pix: &mut Pixmap, x: i32, y: i32, w: i32, h: i32, border_rgb: [u8; 3]) {
    draw_rounded_rect(pix, x as f32, y as f32, w as f32, h as f32, 10.0, [28, 31, 38, 255]);
    stroke_rounded_rect(
        pix,
        x as f32 + 0.5,
        y as f32 + 0.5,
        w as f32 - 1.0,
        h as f32 - 1.0,
        10.0,
        [border_rgb[0], border_rgb[1], border_rgb[2], 150],
        1.0,
    );
}

fn draw_option_pill(
    pix: &mut Pixmap,
    font: UiFont,
    rc: PixelRect,
    selected: bool,
    hovered: bool,
    label: &str,
) {
    let (bg, border) = if selected && hovered {
        ([59, 130, 246, 255], Some([147, 197, 253, 255]))
    } else if selected {
        ([37, 99, 235, 255], Some([96, 165, 250, 255]))
    } else if hovered {
        ([55, 62, 74, 255], Some([75, 85, 99, 255]))
    } else {
        ([38, 42, 51, 255], Some([54, 59, 71, 255]))
    };
    let fg = if selected {
        [255, 255, 255, 255]
    } else {
        [226, 232, 240, 255]
    };
    draw_button(pix, font, rc, bg, border, label, fg);
}

fn draw_button(
    pix: &mut Pixmap,
    font: UiFont,
    rc: PixelRect,
    bg: [u8; 4],
    border: Option<[u8; 4]>,
    label: &str,
    fg: [u8; 4],
) {
    draw_rounded_rect(pix, rc.x as f32, rc.y as f32, rc.w as f32, rc.h as f32, 7.0, bg);
    if let Some(b) = border {
        stroke_rounded_rect(
            pix,
            rc.x as f32 + 0.5,
            rc.y as f32 + 0.5,
            rc.w as f32 - 1.0,
            rc.h as f32 - 1.0,
            7.0,
            b,
            1.0,
        );
    }
    let (tw, th) = measure_text(font, label, 2);
    draw_text(
        pix,
        font,
        label,
        rc.x + (rc.w - tw) / 2,
        rc.y + (rc.h - th) / 2,
        2,
        fg,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_drag_skips_only_stationary_markers() {
        let mut picker = ColorPickerState::from_rgb([0, 0, 0]);
        picker.drag = PickerDrag::Hue;
        assert!(matches!(
            preview_picker_drag(&mut picker, 0, PICKER_H),
            SettingsAction::PreviewBorderColor([0, 0, 0])
        ));
        assert!(matches!(
            preview_picker_drag(&mut picker, 30, PICKER_H + 5),
            SettingsAction::None
        ));
        picker.drag = PickerDrag::Sv;
        assert!(matches!(
            preview_picker_drag(&mut picker, PICKER_W, PICKER_H),
            SettingsAction::PreviewBorderColor([0, 0, 0])
        ));
        assert!(matches!(
            preview_picker_drag(&mut picker, PICKER_W + 5, PICKER_H),
            SettingsAction::None
        ));
        assert!(picker.handle_release());
    }

    #[test]
    fn shortcut_label_tracks_recording_binding_changes_and_fallback() {
        let mut config = AppConfig::default();
        let mut label = HotkeyLabel::default();
        let none = ModifiersState::empty();
        let chord = ModifiersState::CONTROL | ModifiersState::SHIFT;
        assert_eq!(label.display(&config, false, chord), "PrintScreen");
        assert_eq!(label.display(&config, true, none), "Press any key...");
        assert_eq!(label.display(&config, true, chord), "Ctrl + Shift + ...");
        config.hotkey = "control+shift+KeyS".into();
        assert_eq!(label.display(&config, false, none), "Ctrl + Shift + S");
        assert_eq!(
            label.display(&config, true, ModifiersState::ALT),
            "Alt + ..."
        );
        assert_eq!(label.display(&config, false, none), "Ctrl + Shift + S");
        config.hotkey.clear();
        assert_eq!(label.display(&config, false, none), "PrintScreen");
    }

    #[test]
    fn settings_text_fits_layout_across_all_fonts() {
        for &font in &UiFont::ALL {
            let (lbl_w, _) = measure_text(font, font.label(), 2);
            assert!(lbl_w <= 128, "{font:?} label too wide: {lbl_w}");

            let (shot_w, _) = measure_text(font, "Take Screenshot", 2);
            assert!(shot_w <= 192, "{font:?} Take Screenshot too wide: {shot_w}");

            let (hex_w, _) = measure_text(font, "#38BDF8_", 2);
            assert!(hex_w <= 120, "{font:?} hex input too wide: {hex_w}");

            let (st_w, _) = measure_text(font, "Start with Windows", 2);
            assert!(st_w <= 290, "{font:?} startup label too wide: {st_w}");
        }
    }
}

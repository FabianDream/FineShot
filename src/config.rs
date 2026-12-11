use std::fs;
use std::path::PathBuf;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use winit::keyboard::KeyCode;

/// Supported image export formats.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SaveFormat {
    Png,
    Jpeg,
    Webp,
    Bmp,
    Tiff,
    Qoi,
    Tga,
    Gif,
}

impl SaveFormat {
    pub const ALL: [SaveFormat; 8] = [
        SaveFormat::Png,
        SaveFormat::Jpeg,
        SaveFormat::Webp,
        SaveFormat::Bmp,
        SaveFormat::Tiff,
        SaveFormat::Qoi,
        SaveFormat::Tga,
        SaveFormat::Gif,
    ];

    pub fn ext(self) -> &'static str {
        match self {
            SaveFormat::Png => "png",
            SaveFormat::Jpeg => "jpg",
            SaveFormat::Webp => "webp",
            SaveFormat::Bmp => "bmp",
            SaveFormat::Tiff => "tiff",
            SaveFormat::Qoi => "qoi",
            SaveFormat::Tga => "tga",
            SaveFormat::Gif => "gif",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            SaveFormat::Png => "PNG",
            SaveFormat::Jpeg => "JPG",
            SaveFormat::Webp => "WEBP",
            SaveFormat::Bmp => "BMP",
            SaveFormat::Tiff => "TIFF",
            SaveFormat::Qoi => "QOI",
            SaveFormat::Tga => "TGA",
            SaveFormat::Gif => "GIF",
        }
    }

    pub fn filter_name(self) -> &'static str {
        match self {
            SaveFormat::Png => "PNG Image (*.png)",
            SaveFormat::Jpeg => "JPEG Image (*.jpg, *.jpeg)",
            SaveFormat::Webp => "WebP Image (*.webp)",
            SaveFormat::Bmp => "BMP Bitmap (*.bmp)",
            SaveFormat::Tiff => "TIFF Image (*.tiff, *.tif)",
            SaveFormat::Qoi => "QOI Image (*.qoi)",
            SaveFormat::Tga => "TGA Image (*.tga)",
            SaveFormat::Gif => "GIF Image (*.gif)",
        }
    }

    pub fn filter_exts(self) -> &'static [&'static str] {
        match self {
            SaveFormat::Png => &["png"],
            SaveFormat::Jpeg => &["jpg", "jpeg"],
            SaveFormat::Webp => &["webp"],
            SaveFormat::Bmp => &["bmp"],
            SaveFormat::Tiff => &["tiff", "tif"],
            SaveFormat::Qoi => &["qoi"],
            SaveFormat::Tga => &["tga"],
            SaveFormat::Gif => &["gif"],
        }
    }

    pub fn from_ext(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "png" => Some(SaveFormat::Png),
            "jpg" | "jpeg" => Some(SaveFormat::Jpeg),
            "webp" => Some(SaveFormat::Webp),
            "bmp" => Some(SaveFormat::Bmp),
            "tif" | "tiff" => Some(SaveFormat::Tiff),
            "qoi" => Some(SaveFormat::Qoi),
            "tga" => Some(SaveFormat::Tga),
            "gif" => Some(SaveFormat::Gif),
            _ => None,
        }
    }
}

/// Selectable UI fonts for Settings and Overlay badges.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum UiFont {
    #[default]
    Pixel,
    SegoeUi,
    Consolas,
    Arial,
    Georgia,
    Verdana,
}

impl UiFont {
    pub const ALL: [UiFont; 6] = [
        UiFont::Pixel,
        UiFont::SegoeUi,
        UiFont::Consolas,
        UiFont::Arial,
        UiFont::Georgia,
        UiFont::Verdana,
    ];

    pub fn id(self) -> &'static str {
        match self {
            UiFont::Pixel => "pixel",
            UiFont::SegoeUi => "segoe_ui",
            UiFont::Consolas => "consolas",
            UiFont::Arial => "arial",
            UiFont::Georgia => "georgia",
            UiFont::Verdana => "verdana",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            UiFont::Pixel => "Pixel",
            UiFont::SegoeUi => "Segoe UI",
            UiFont::Consolas => "Consolas",
            UiFont::Arial => "Arial",
            UiFont::Georgia => "Georgia",
            UiFont::Verdana => "Verdana",
        }
    }

    pub fn win32_face(self) -> Option<&'static str> {
        match self {
            UiFont::Pixel => None,
            UiFont::SegoeUi => Some("Segoe UI"),
            UiFont::Consolas => Some("Consolas"),
            UiFont::Arial => Some("Arial"),
            UiFont::Georgia => Some("Georgia"),
            UiFont::Verdana => Some("Verdana"),
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pixel" => Some(UiFont::Pixel),
            "segoe_ui" | "segoe ui" | "segoeui" => Some(UiFont::SegoeUi),
            "consolas" => Some(UiFont::Consolas),
            "arial" => Some(UiFont::Arial),
            "georgia" => Some(UiFont::Georgia),
            "verdana" => Some(UiFont::Verdana),
            _ => None,
        }
    }
}

/// Preset border colour entry shown in Settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BorderColorPreset {
    pub name: &'static str,
    pub rgb: [u8; 3],
}

pub const DEFAULT_BORDER_COLOR: [u8; 3] = [56, 189, 248];

pub const BORDER_COLOR_PRESETS: [BorderColorPreset; 9] = [
    BorderColorPreset { name: "Sky", rgb: [56, 189, 248] },
    BorderColorPreset { name: "Blue", rgb: [59, 130, 246] },
    BorderColorPreset { name: "Green", rgb: [34, 197, 94] },
    BorderColorPreset { name: "Yellow", rgb: [250, 204, 21] },
    BorderColorPreset { name: "Orange", rgb: [255, 115, 29] },
    BorderColorPreset { name: "Red", rgb: [255, 24, 36] },
    BorderColorPreset { name: "Crimson", rgb: [255, 0, 85] },
    BorderColorPreset { name: "Purple", rgb: [168, 85, 247] },
    BorderColorPreset { name: "White", rgb: [248, 250, 252] },
];

pub fn parse_hex_rgb(s: &str) -> Option<[u8; 3]> {
    let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

pub fn format_hex_rgb(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

#[inline]
pub fn rgb_to_xrgb(rgb: [u8; 3]) -> u32 {
    ((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | (rgb[2] as u32)
}

pub fn border_color_name(rgb: [u8; 3]) -> Option<&'static str> {
    BORDER_COLOR_PRESETS
        .iter()
        .find(|p| p.rgb == rgb)
        .map(|p| p.name)
}

/// Persistent user configuration stored in `%APPDATA%\FineShot\config.ini`.
#[derive(Clone, Debug)]
pub struct AppConfig {
    pub hotkey: String,
    pub default_format: SaveFormat,
    pub font: UiFont,
    pub border_color: [u8; 3],
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            hotkey: "PrintScreen".to_string(),
            default_format: SaveFormat::Png,
            font: UiFont::Pixel,
            border_color: DEFAULT_BORDER_COLOR,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> Option<PathBuf> {
        #[cfg(target_os = "windows")]
        let base = std::env::var_os("APPDATA").map(PathBuf::from);
        #[cfg(not(target_os = "windows"))]
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));

        base.map(|dir| dir.join("FineShot").join("config.ini"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(contents) = fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse(&contents)
    }

    pub fn parse(contents: &str) -> Self {
        let mut cfg = Self::default();
        for line in contents.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim();
                let val = v.trim();
                match key {
                    "hotkey" if !val.is_empty() && val.parse::<HotKey>().is_ok() => {
                        cfg.hotkey = val.to_string();
                    }
                    "default_format" => {
                        if let Some(fmt) = SaveFormat::from_ext(val) {
                            cfg.default_format = fmt;
                        }
                    }
                    "font" => {
                        if let Some(font) = UiFont::from_id(val) {
                            cfg.font = font;
                        }
                    }
                    "border_color" => {
                        if let Some(rgb) = parse_hex_rgb(val) {
                            cfg.border_color = rgb;
                        }
                    }
                    _ => {}
                }
            }
        }
        cfg
    }

    pub fn serialize(&self) -> String {
        format!(
            "hotkey={}\ndefault_format={}\nfont={}\nborder_color={}\n",
            self.hotkey,
            self.default_format.ext(),
            self.font.id(),
            format_hex_rgb(self.border_color),
        )
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = Self::config_path() else {
            return Err("Could not locate user config directory".to_string());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config dir: {e}"))?;
        }
        fs::write(&path, self.serialize())
            .map_err(|e| format!("Failed to write config: {e}"))
    }

    pub fn parsed_hotkey(&self) -> HotKey {
        self.hotkey
            .parse::<HotKey>()
            .unwrap_or_else(|_| HotKey::new(None, Code::PrintScreen))
    }
}

/// Formats a `HotKey` into a clean human-readable label (e.g. `Ctrl + Shift + S`).
pub fn format_hotkey_label(hk: HotKey) -> String {
    let mut out = String::with_capacity(24);
    let mut push_part = |part: &str| {
        if !out.is_empty() {
            out.push_str(" + ");
        }
        out.push_str(part);
    };
    if hk.mods.contains(Modifiers::CONTROL) {
        push_part("Ctrl");
    }
    if hk.mods.contains(Modifiers::SHIFT) {
        push_part("Shift");
    }
    if hk.mods.contains(Modifiers::ALT) {
        push_part("Alt");
    }
    if hk.mods.contains(Modifiers::META) {
        push_part("Win");
    }
    let raw_key = hk.key.to_string();
    let nice_key = raw_key
        .strip_prefix("Key")
        .or_else(|| raw_key.strip_prefix("Digit"))
        .unwrap_or(&raw_key);
    push_part(nice_key);
    out
}

/// Converts a `winit` `KeyCode` into a `global_hotkey::hotkey::Code`,
/// returning `None` for pure modifier keys or unmapped keys.
pub fn winit_keycode_to_hotkey_code(key: KeyCode) -> Option<Code> {
    use KeyCode as K;
    Some(match key {
        K::PrintScreen => Code::PrintScreen,
        K::ScrollLock => Code::ScrollLock,
        K::Pause => Code::Pause,
        K::Insert => Code::Insert,
        K::Delete => Code::Delete,
        K::Home => Code::Home,
        K::End => Code::End,
        K::PageUp => Code::PageUp,
        K::PageDown => Code::PageDown,
        K::Space => Code::Space,
        K::Tab => Code::Tab,
        K::Enter => Code::Enter,
        K::Backspace => Code::Backspace,
        K::ArrowUp => Code::ArrowUp,
        K::ArrowDown => Code::ArrowDown,
        K::ArrowLeft => Code::ArrowLeft,
        K::ArrowRight => Code::ArrowRight,
        K::Backquote => Code::Backquote,
        K::Minus => Code::Minus,
        K::Equal => Code::Equal,
        K::BracketLeft => Code::BracketLeft,
        K::BracketRight => Code::BracketRight,
        K::Backslash => Code::Backslash,
        K::Semicolon => Code::Semicolon,
        K::Quote => Code::Quote,
        K::Comma => Code::Comma,
        K::Period => Code::Period,
        K::Slash => Code::Slash,
        K::Digit0 => Code::Digit0,
        K::Digit1 => Code::Digit1,
        K::Digit2 => Code::Digit2,
        K::Digit3 => Code::Digit3,
        K::Digit4 => Code::Digit4,
        K::Digit5 => Code::Digit5,
        K::Digit6 => Code::Digit6,
        K::Digit7 => Code::Digit7,
        K::Digit8 => Code::Digit8,
        K::Digit9 => Code::Digit9,
        K::KeyA => Code::KeyA,
        K::KeyB => Code::KeyB,
        K::KeyC => Code::KeyC,
        K::KeyD => Code::KeyD,
        K::KeyE => Code::KeyE,
        K::KeyF => Code::KeyF,
        K::KeyG => Code::KeyG,
        K::KeyH => Code::KeyH,
        K::KeyI => Code::KeyI,
        K::KeyJ => Code::KeyJ,
        K::KeyK => Code::KeyK,
        K::KeyL => Code::KeyL,
        K::KeyM => Code::KeyM,
        K::KeyN => Code::KeyN,
        K::KeyO => Code::KeyO,
        K::KeyP => Code::KeyP,
        K::KeyQ => Code::KeyQ,
        K::KeyR => Code::KeyR,
        K::KeyS => Code::KeyS,
        K::KeyT => Code::KeyT,
        K::KeyU => Code::KeyU,
        K::KeyV => Code::KeyV,
        K::KeyW => Code::KeyW,
        K::KeyX => Code::KeyX,
        K::KeyY => Code::KeyY,
        K::KeyZ => Code::KeyZ,
        K::F1 => Code::F1,
        K::F2 => Code::F2,
        K::F3 => Code::F3,
        K::F4 => Code::F4,
        K::F5 => Code::F5,
        K::F6 => Code::F6,
        K::F7 => Code::F7,
        K::F8 => Code::F8,
        K::F9 => Code::F9,
        K::F10 => Code::F10,
        K::F11 => Code::F11,
        K::F12 => Code::F12,
        K::F13 => Code::F13,
        K::F14 => Code::F14,
        K::F15 => Code::F15,
        K::F16 => Code::F16,
        K::F17 => Code::F17,
        K::F18 => Code::F18,
        K::F19 => Code::F19,
        K::F20 => Code::F20,
        K::F21 => Code::F21,
        K::F22 => Code::F22,
        K::F23 => Code::F23,
        K::F24 => Code::F24,
        K::Numpad0 => Code::Numpad0,
        K::Numpad1 => Code::Numpad1,
        K::Numpad2 => Code::Numpad2,
        K::Numpad3 => Code::Numpad3,
        K::Numpad4 => Code::Numpad4,
        K::Numpad5 => Code::Numpad5,
        K::Numpad6 => Code::Numpad6,
        K::Numpad7 => Code::Numpad7,
        K::Numpad8 => Code::Numpad8,
        K::Numpad9 => Code::Numpad9,
        K::NumpadAdd => Code::NumpadAdd,
        K::NumpadSubtract => Code::NumpadSubtract,
        K::NumpadMultiply => Code::NumpadMultiply,
        K::NumpadDivide => Code::NumpadDivide,
        K::NumpadDecimal => Code::NumpadDecimal,
        K::NumpadEnter => Code::NumpadEnter,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_preserves_hotkey_and_format() {
        let cfg = AppConfig {
            hotkey: "control+shift+KeyS".to_string(),
            default_format: SaveFormat::Jpeg,
            font: UiFont::Consolas,
            border_color: [239, 68, 68],
        };
        let parsed = AppConfig::parse(&cfg.serialize());
        assert_eq!(parsed.hotkey, "control+shift+KeyS");
        assert_eq!(parsed.default_format, SaveFormat::Jpeg);
        assert_eq!(parsed.font, UiFont::Consolas);
        assert_eq!(parsed.border_color, [239, 68, 68]);
    }

    #[test]
    fn invalid_config_values_fall_back_safely() {
        let parsed = AppConfig::parse(
            "hotkey=NotARealKey\ndefault_format=xyz\nfont=ComicSans\nborder_color=nope\n",
        );
        assert_eq!(parsed.hotkey, "PrintScreen");
        assert_eq!(parsed.default_format, SaveFormat::Png);
        assert_eq!(parsed.font, UiFont::Pixel);
        assert_eq!(parsed.border_color, DEFAULT_BORDER_COLOR);
    }

    #[test]
    fn hex_rgb_parses_and_formats_roundtrip() {
        assert_eq!(parse_hex_rgb("#38bdf8"), Some([56, 189, 248]));
        assert_eq!(parse_hex_rgb("  ef4444 "), Some([239, 68, 68]));
        assert_eq!(parse_hex_rgb("#12345"), None);
        assert_eq!(parse_hex_rgb("#GGGGGG"), None);
        assert_eq!(format_hex_rgb([56, 189, 248]), "#38BDF8");
        assert_eq!(rgb_to_xrgb([56, 189, 248]), 0x0038_BDF8);
    }

    #[test]
    fn ui_font_ids_roundtrip_all_variants() {
        for &font in &UiFont::ALL {
            assert_eq!(UiFont::from_id(font.id()), Some(font));
        }
    }

    #[test]
    fn hotkey_label_formats_nicely() {
        let hk = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyS);
        assert_eq!(format_hotkey_label(hk), "Ctrl + Shift + S");
    }
}

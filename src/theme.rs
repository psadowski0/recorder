//! Follows the Omarchy desktop: the theme palette, its corner rounding and
//! the files that change while the app runs.
//!
//! Omarchy keeps the active theme in `~/.local/state/omarchy/current/theme`.
//! Theme files are written by hand as well as by the theme switcher, so the
//! parser accepts quoted values, bare hex values and trailing comments.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use notify::Watcher;

/// Omarchy's default accent when no theme is installed.
pub const FALLBACK_ACCENT: &str = "#FFD60A";
const FALLBACK_BG: &str = "#16161e";
const FALLBACK_FG: &str = "#e6e6e6";

#[derive(Clone, Debug, Default)]
pub struct Theme {
    colors: HashMap<String, String>,
}

impl Theme {
    pub fn load(path: &Path) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Self {
        Self {
            colors: parse_colors(text).into_iter().collect(),
        }
    }

    pub fn color(&self, key: &str) -> Option<&str> {
        self.colors.get(key).map(String::as_str)
    }

    fn or(&self, key: &str, fallback: &str) -> String {
        self.color(key).unwrap_or(fallback).to_string()
    }

    pub fn accent(&self) -> String {
        self.or("accent", FALLBACK_ACCENT)
    }

    pub fn background(&self) -> String {
        self.or("background", FALLBACK_BG)
    }

    pub fn foreground(&self) -> String {
        self.or("foreground", FALLBACK_FG)
    }

    pub fn selection(&self) -> String {
        self.or("selection", &mix(&self.background(), &self.foreground(), 0.12))
    }

    pub fn muted(&self) -> String {
        self.or("muted", &mix(&self.background(), &self.foreground(), 0.48))
    }

    pub fn red(&self) -> String {
        self.or("red", "#e06c75")
    }

    pub fn green(&self) -> String {
        self.or("green", "#98c379")
    }

    /// A surface slightly lifted from the window background.
    pub fn surface(&self) -> String {
        mix(&self.background(), &self.foreground(), 0.055)
    }

    pub fn border(&self) -> String {
        mix(&self.background(), &self.foreground(), 0.14)
    }

    /// The unlit part of the level meter.
    pub fn colors_off(&self) -> String {
        mix(&self.background(), &self.foreground(), 0.10)
    }

    /// A color that reads on top of the accent, taken from the theme's own
    /// background and foreground rather than a fixed white.
    pub fn accent_foreground(&self) -> String {
        let accent = self.accent();
        let bg = self.background();
        let fg = self.foreground();
        if contrast(&accent, &bg) >= contrast(&accent, &fg) {
            bg
        } else {
            fg
        }
    }

    /// The CSS custom properties every widget style is built from.
    pub fn variables(&self, _radius: u32, base_size: u32) -> String {
        format!(
            "@define-color bg {bg};\n\
             @define-color fg {fg};\n\
             @define-color accent {accent};\n\
             @define-color accent_fg {accent_fg};\n\
             @define-color muted {muted};\n\
             @define-color selection {selection};\n\
             @define-color red {red};\n\
             @define-color green {green};\n\
             @define-color surface {surface};\n\
             @define-color border {border};\n\
             window.recorder {{ font-size: {base_size}px; }}\n",
            bg = self.background(),
            fg = self.foreground(),
            accent = self.accent(),
            accent_fg = self.accent_foreground(),
            muted = self.muted(),
            selection = self.selection(),
            red = self.red(),
            green = self.green(),
            surface = self.surface(),
            border = self.border(),
            base_size = base_size,
        )
    }
}

/// Parses Omarchy's `colors.toml` leniently: `key = "#ffffff"`,
/// `key = #ffffff` and `key = ffffff # note` all yield a color.
pub fn parse_colors(text: &str) -> Vec<(String, String)> {
    let mut colors = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        if let Some(value) = parse_value(raw.trim()) {
            colors.push((key.to_string(), normalize_color(value)));
        }
    }
    colors
}

fn parse_value(raw: &str) -> Option<&str> {
    if raw.is_empty() {
        return None;
    }
    if let Some(rest) = raw.strip_prefix('"') {
        let end = rest.find('"')?;
        return Some(&rest[..end]);
    }
    // A bare value runs to whitespace or a comment; a leading '#' is part of
    // the color itself, not the start of a comment.
    let value = if raw.starts_with('#') {
        raw.split_whitespace().next().unwrap_or("")
    } else {
        raw.split(['#', ' ', '\t']).next().unwrap_or("")
    };
    (!value.is_empty()).then_some(value)
}

fn normalize_color(value: &str) -> String {
    let value = value.trim();
    let is_hex = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit());
    if !value.starts_with('#') && matches!(value.len(), 3 | 6 | 8) && is_hex(value) {
        format!("#{value}")
    } else {
        value.to_string()
    }
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa` to an RGB triple, alpha ignored.
pub fn parse_hex(color: &str) -> Option<(u8, u8, u8)> {
    let hex = color.trim().trim_start_matches('#');
    let expand = |c: u8| (c << 4) | c;
    match hex.len() {
        3 => {
            let mut it = hex.chars().map(|c| c.to_digit(16).map(|d| d as u8));
            Some((
                expand(it.next()??),
                expand(it.next()??),
                expand(it.next()??),
            ))
        }
        6 | 8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some((r, g, b))
        }
        _ => None,
    }
}

/// Perceived brightness, 0 (black) to 1 (white).
pub fn luminance(color: &str) -> f64 {
    let Some((r, g, b)) = parse_hex(color) else {
        return 0.0;
    };
    let channel = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

pub fn contrast(a: &str, b: &str) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Blends `b` into `a` by `t` (0..=1), returning a hex color.
pub fn mix(a: &str, b: &str, t: f64) -> String {
    let (Some(a), Some(b)) = (parse_hex(a), parse_hex(b)) else {
        return a.to_string();
    };
    let t = t.clamp(0.0, 1.0);
    let blend = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        blend(a.0, b.0),
        blend(a.1, b.1),
        blend(a.2, b.2)
    )
}

/// The active theme's `colors.toml`, if Omarchy is installed.
pub fn colors_path() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let path = home.join(".local/state/omarchy/current/theme/colors.toml");
    path.is_file().then_some(path)
}

/// Hyprland's window rounding, which Omarchy's apps match for their own
/// corners. Zero on the stock configuration.
pub fn hypr_rounding() -> u32 {
    let Ok(output) = std::process::Command::new("hyprctl")
        .args(["getoption", "decoration:rounding"])
        .output()
    else {
        return 0;
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.trim().strip_prefix("int:"))
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(0)
}

/// Omarchy's UI font size, which the app's own type scales from.
pub fn omarchy_base_size() -> u32 {
    let Some(home) = dirs::home_dir() else {
        return 12;
    };
    let text = std::fs::read_to_string(home.join(".config/omarchy/shell.toml")).unwrap_or_default();
    parse_base_size(&text).unwrap_or(12)
}

pub fn parse_base_size(text: &str) -> Option<u32> {
    let doc: toml::Table = text.parse().ok()?;
    doc.get("font")?
        .get("base-size")?
        .as_integer()
        .map(|n| n.max(6) as u32)
}

/// Omarchy's chosen UI language, like `da` or `pt-BR`.
pub fn omarchy_language() -> Option<String> {
    let home = dirs::home_dir()?;
    let text = std::fs::read_to_string(home.join(".config/omarchy/language")).ok()?;
    let code = text.trim();
    (!code.is_empty()).then(|| code.to_string())
}

/// Watches the theme, language and font size files, re-arming after every
/// change: a theme switch replaces files and symlinks, which ends a watch.
/// Events arrive on the returned channel; the thread lives for the process.
pub fn watch_desktop(sender: async_channel::Sender<DesktopEvent>) {
    thread::spawn(move || {
        loop {
            let (tx, rx) = std::sync::mpsc::channel();
            let Ok(mut watcher) = notify::recommended_watcher(move |event| {
                let _ = tx.send(event);
            }) else {
                return;
            };
            for root in watch_roots() {
                let _ = watcher.watch(&root, notify::RecursiveMode::NonRecursive);
            }
            // Block until something changes, then re-arm from scratch.
            for event in rx {
                let Ok(event) = event else { continue };
                if event.kind.is_access() {
                    continue;
                }
                let _ = sender.send_blocking(DesktopEvent::FilesChanged);
                break;
            }
            thread::sleep(Duration::from_millis(120));
        }
    });
}

fn watch_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(path) = colors_path().or_else(|| dirs::home_dir().map(|h| h.join(".local/state/omarchy/current/theme/colors.toml"))) {
        roots.push(nearest_existing(path));
    }
    if let Some(home) = dirs::home_dir() {
        let config = home.join(".config/omarchy");
        if config.is_dir() {
            roots.push(config);
        }
    }
    roots.sort();
    roots.dedup();
    roots
}

fn nearest_existing(path: PathBuf) -> PathBuf {
    let mut path = path;
    loop {
        if path.exists() {
            return path;
        }
        if !path.pop() {
            return PathBuf::from("/");
        }
    }
}

/// Watches Hyprland's event socket for `configreloaded`, then re-reads the
/// rounding, the way Omarchy's own shell follows it. Silent without Hyprland.
pub fn watch_hyprland_rounding(sender: async_channel::Sender<u32>) {
    let (Some(signature), Some(runtime)) = (
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE"),
        std::env::var_os("XDG_RUNTIME_DIR"),
    ) else {
        return;
    };
    let socket = Path::new(&runtime)
        .join("hypr")
        .join(&signature)
        .join(".socket2.sock");
    thread::spawn(move || loop {
        match UnixStream::connect(&socket) {
            Ok(stream) => {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if line.starts_with("configreloaded") {
                        let _ = sender.send_blocking(hypr_rounding());
                    }
                }
            }
            Err(_) => thread::sleep(Duration::from_secs(3)),
        }
        thread::sleep(Duration::from_secs(1));
    });
}

#[derive(Clone, Copy, Debug)]
pub enum DesktopEvent {
    FilesChanged,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_bare_and_commented_colors() {
        let colors = parse_colors(
            "mode = \"dark\"\n\
             accent = \"#8d8d8d\"\n\
             background = #000000\n\
             foreground = ffffff # white\n\
             red = \"#a4a4a4\" # grey theme\n",
        );
        let map: HashMap<_, _> = colors.into_iter().collect();
        assert_eq!(map["mode"], "dark");
        assert_eq!(map["accent"], "#8d8d8d");
        assert_eq!(map["background"], "#000000");
        assert_eq!(map["foreground"], "#ffffff");
        assert_eq!(map["red"], "#a4a4a4");
    }

    #[test]
    fn accent_foreground_contrasts_with_the_accent() {
        let theme = Theme::parse(
            "accent = \"#ffd60a\"\nbackground = \"#111111\"\nforeground = \"#eeeeee\"",
        );
        assert_eq!(theme.accent_foreground(), "#111111");
        let theme = Theme::parse(
            "accent = \"#222222\"\nbackground = \"#111111\"\nforeground = \"#eeeeee\"",
        );
        assert_eq!(theme.accent_foreground(), "#eeeeee");
    }

    #[test]
    fn mixes_and_parses_hex() {
        assert_eq!(parse_hex("#fff"), Some((255, 255, 255)));
        assert_eq!(parse_hex("#00000080"), Some((0, 0, 0)));
        assert_eq!(mix("#000000", "#ffffff", 0.5), "#808080");
    }

    #[test]
    fn reads_base_size_from_shell_toml() {
        assert_eq!(parse_base_size("[font]\nbase-size = 14\n"), Some(14));
        assert_eq!(parse_base_size(""), None);
    }
}

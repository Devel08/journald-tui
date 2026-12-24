use std::fs;
use std::path::PathBuf;

use ratatui::style::Color;
use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub theme: Theme,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub header_bg: Color,
    pub header_fg: Color,
    pub selected_bg: Color,
    pub priority_critical_fg: Color,
    pub priority_warning_fg: Color,
    pub priority_normal_fg: Color,
    pub metadata_label_fg: Color,
    pub status_bar_bg: Color,
    pub status_bar_fg: Color,
}

impl Default for Theme {
    // thats like a fallback if something fails
    fn default() -> Self {
        Self {
            header_bg: Color::LightBlue,
            header_fg: Color::Black,
            selected_bg: Color::DarkGray,
            priority_critical_fg: Color::Red,
            priority_warning_fg: Color::LightYellow,
            priority_normal_fg: Color::Gray,
            metadata_label_fg: Color::Cyan,
            status_bar_bg: Color::Gray,
            status_bar_fg: Color::Black,
        }
    }
}

impl Config {
    fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(base.join("journald-tui").join("config.toml"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::default_path() else {
            return Self::default();
        };

        // TODO: maybe thats a toctou?
        if !path.exists() {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(&path, EXAMPLE_CONFIG);
            return Self::default();
        }

        match fs::read_to_string(&path)
            .map_err(|err| err.to_string())
            .and_then(|contents| toml::from_str(&contents).map_err(|err| err.to_string()))
        {
            Ok(config) => config,
            Err(err) => {
                eprintln!("Failed to load config at {}: {err}", path.display());
                Self::default()
            }
        }
    }
}

// Maybe we should move that to a file and just read it with std::fs?
pub const EXAMPLE_CONFIG: &str = r##"[theme]
header_bg = "lightblue"
header_fg = "black"
selected_bg = "darkgray"

priority_critical_fg = "red"
priority_warning_fg = "lightyellow"
priority_normal_fg = "gray"

metadata_label_fg = "cyan"
status_bar_bg = "gray"
status_bar_fg = "black"
"##;

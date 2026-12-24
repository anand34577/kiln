use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use directories::{ProjectDirs, UserDirs};
use serde::{Deserialize, Serialize};

use crate::{CoreError, Result};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    Midnight,
    Linen,
    HighContrast,
}

impl Theme {
    pub const ALL: [Self; 5] = [
        Self::Dark,
        Self::Midnight,
        Self::Light,
        Self::Linen,
        Self::HighContrast,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Graphite",
            Self::Midnight => "Midnight",
            Self::Light => "Paper",
            Self::Linen => "Linen",
            Self::HighContrast => "High contrast",
        }
    }
}

/// How tightly the workbench packs rows and controls.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

impl Density {
    pub fn label(self) -> &'static str {
        match self {
            Self::Comfortable => "Comfortable",
            Self::Compact => "Compact",
        }
    }
}

/// What the serial monitor appends to a line before sending it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    None,
    #[default]
    Newline,
    CarriageReturn,
    Both,
}

impl LineEnding {
    pub const ALL: [Self; 4] = [Self::None, Self::Newline, Self::CarriageReturn, Self::Both];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "No ending",
            Self::Newline => "LF",
            Self::CarriageReturn => "CR",
            Self::Both => "CR + LF",
        }
    }

    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::None => b"",
            Self::Newline => b"\n",
            Self::CarriageReturn => b"\r",
            Self::Both => b"\r\n",
        }
    }
}

/// User preferences are kept separate from secrets and provider credentials.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub sketchbook: Option<PathBuf>,
    pub arduino_cli: PathBuf,
    pub platformio: PathBuf,
    pub platformio_allow_package_installs: bool,
    /// clangd, for diagnostics, completion and navigation while typing.
    pub language_server: PathBuf,
    pub use_language_server: bool,
    /// Empty means the one that comes with the board's toolchain.
    pub debugger: PathBuf,
    /// Where a debug probe's GDB server listens, as `host:port`.
    pub debug_server: String,
    pub board: String,
    pub platformio_environment: Option<String>,
    pub port: Option<String>,
    pub baud_rate: u32,
    pub line_ending: LineEnding,
    pub theme: Theme,
    pub editor_theme: Option<Theme>,
    pub density: Density,
    /// Interface zoom, 1.0 being the natural size for this screen.
    pub ui_scale: f32,
    pub editor_font_size: f32,
    /// Draw pairs such as `!=` as one symbol.
    pub code_ligatures: bool,
    pub format_on_save: bool,
    /// Shell used by the integrated terminal. Empty means "pick the platform
    /// default", which is PowerShell on Windows and `$SHELL` on Unix.
    pub terminal_shell: String,
    pub build_jobs: usize,
    pub verbose_build: bool,
    pub warning_level: String,
    pub additional_board_urls: Vec<String>,
    pub sidebar_open: bool,
    pub structure_open: bool,
    pub assistant_open: bool,
    pub ai_provider: String,
    /// The model chosen for a provider, by provider id. Empty means the
    /// provider's own default from agents.toml.
    pub ai_models: BTreeMap<String, String>,
    pub console_open: bool,
    /// Restored window size in points, and whether it was maximised.
    pub window_size: Option<[f32; 2]>,
    pub window_maximized: bool,
    pub recent_projects: Vec<PathBuf>,
    /// An optional release feed override. Empty uses the official GitHub releases.
    pub update_feed: String,
    pub check_for_updates: bool,
    /// Plugins that may run, by the digest of the version that was allowed.
    pub allowed_plugins: BTreeMap<String, String>,
    pub plugin_catalog_url: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sketchbook: None,
            arduino_cli: PathBuf::from("arduino-cli"),
            platformio: PathBuf::from("pio"),
            platformio_allow_package_installs: false,
            language_server: PathBuf::from("clangd"),
            use_language_server: true,
            debugger: PathBuf::new(),
            debug_server: "localhost:3333".to_string(),
            board: "arduino:avr:uno".to_string(),
            platformio_environment: None,
            port: None,
            baud_rate: 115_200,
            line_ending: LineEnding::Newline,
            theme: Theme::Dark,
            editor_theme: None,
            density: Density::Comfortable,
            ui_scale: 1.0,
            editor_font_size: 14.0,
            code_ligatures: false,
            format_on_save: false,
            terminal_shell: String::new(),
            build_jobs: 0,
            verbose_build: false,
            warning_level: "default".to_string(),
            additional_board_urls: Vec::new(),
            sidebar_open: true,
            structure_open: true,
            assistant_open: false,
            ai_provider: String::new(),
            ai_models: BTreeMap::new(),
            console_open: false,
            window_size: None,
            window_maximized: false,
            recent_projects: Vec::new(),
            update_feed: String::new(),
            check_for_updates: true,
            allowed_plugins: BTreeMap::new(),
            plugin_catalog_url: String::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SettingsStore {
    path: PathBuf,
}

/// The folder the Arduino IDE keeps sketches in unless told otherwise.
pub fn default_sketchbook() -> Option<PathBuf> {
    let dirs = UserDirs::new()?;
    Some(dirs.document_dir()?.join("Arduino"))
}

impl SettingsStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn platform_default() -> Result<Self> {
        let dirs = ProjectDirs::from("studio", "kiln", "kiln")
            .ok_or_else(|| CoreError::Config("cannot determine the config directory".into()))?;
        Ok(Self::new(dirs.config_dir().join("settings.toml")))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Settings> {
        let mut loaded: Settings = match fs::read_to_string(&self.path) {
            Ok(contents) => toml::from_str(&contents)
                .map_err(|error| CoreError::Config(format!("{}: {error}", self.path.display()))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(error) => Err(error.into()),
        }?;
        if crate::starter::active().is_some() {
            crate::starter::adopt(&mut loaded.arduino_cli);
        }
        Ok(loaded)
    }

    pub fn save(&self, settings: &Settings) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let contents = toml::to_string_pretty(settings)
            .map_err(|error| CoreError::Config(error.to_string()))?;
        crate::atomic_write(&self.path, contents.as_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_without_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(directory.path().join("settings.toml"));
        let settings = Settings {
            board: "esp32:esp32:esp32s3".into(),
            editor_font_size: 16.0,
            check_for_updates: false,
            ..Settings::default()
        };
        store.save(&settings).unwrap();
        assert_eq!(store.load().unwrap().board, settings.board);
        assert_eq!(store.load().unwrap().editor_font_size, 16.0);
        assert!(!store.load().unwrap().platformio_allow_package_installs);
        assert!(!store.load().unwrap().check_for_updates);
        assert!(store.load().unwrap().terminal_shell.is_empty());
    }

    #[test]
    fn a_settings_file_without_a_terminal_shell_still_loads() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        std::fs::write(
            &path,
            "board = \"arduino:avr:uno\"
",
        )
        .unwrap();
        let settings = SettingsStore::new(path).load().unwrap();
        assert_eq!(settings.board, "arduino:avr:uno");
        assert!(settings.check_for_updates);
        assert!(settings.terminal_shell.is_empty());
    }
}

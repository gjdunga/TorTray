//! Application settings stored in `%APPDATA%\TorTray\config.toml`.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::Serialize;

use crate::bridges;
use crate::torrc;

/// Name of the folder under `%APPDATA%` that holds TorTray files.
pub const APP_DIR_NAME: &str = "TorTray";
/// Default SOCKS port written to the torrc.
pub const DEFAULT_SOCKS_PORT: u16 = 9050;
/// Default control port written to the torrc.
pub const DEFAULT_CONTROL_PORT: u16 = 9151;
/// Tor log level used by the torrc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    /// Tor notice level (default).
    #[default]
    Notice,
    /// Tor info level.
    Info,
    /// Tor debug level.
    Debug,
}

impl LogLevel {
    /// All selectable log levels, in display order.
    pub const ALL: [LogLevel; 3] = [LogLevel::Notice, LogLevel::Info, LogLevel::Debug];

    /// Text written to the torrc `Log` line.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Notice => "notice",
            Self::Info => "info",
            Self::Debug => "debug",
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// File locations under the TorTray application directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    dir: PathBuf,
}

impl AppPaths {
    /// Create paths for the given application directory.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Default directory: `%APPDATA%\TorTray`, or a temp folder if `APPDATA` is missing.
    pub fn default_dir() -> PathBuf {
        match std::env::var_os("APPDATA") {
            Some(base) => PathBuf::from(base).join(APP_DIR_NAME),
            None => std::env::temp_dir().join(APP_DIR_NAME),
        }
    }

    /// The application directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Path of `config.toml`.
    pub fn config_file(&self) -> PathBuf {
        self.dir.join("config.toml")
    }

    /// Path of the generated `torrc`.
    pub fn torrc_file(&self) -> PathBuf {
        self.dir.join("torrc")
    }

    /// Default tor `DataDirectory`.
    pub fn default_data_dir(&self) -> PathBuf {
        self.dir.join("data")
    }

    /// Path of `logs\tor.log`.
    pub fn log_file(&self) -> PathBuf {
        self.dir.join("logs").join("tor.log")
    }
}

/// Default bundle folder: `vendor/` next to the executable, or the crate
/// `vendor/` folder in debug builds.
pub fn default_bundle_dir() -> PathBuf {
    if cfg!(debug_assertions) {
        return PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor");
    }
    match std::env::current_exe() {
        Ok(exe) => exe
            .parent()
            .map(|parent| parent.join("vendor"))
            .unwrap_or_else(|| PathBuf::from("vendor")),
        Err(_) => PathBuf::from("vendor"),
    }
}

/// TorTray settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Settings {
    /// Local SOCKS port.
    pub socks_port: u16,
    /// Local control port.
    pub control_port: u16,
    /// Tor data directory.
    pub data_dir: PathBuf,
    /// Tor log level.
    pub log_level: LogLevel,
    /// Use bridges (`UseBridges 1`).
    pub use_bridges: bool,
    /// Bridge lines.
    pub bridges: Vec<String>,
    /// Path of the lyrebird pluggable transport binary.
    pub lyrebird_path: PathBuf,
    /// `ExitNodes` value; empty means no `ExitNodes` line.
    pub exit_nodes: String,
    /// Strict exit node selection (`StrictNodes 1`).
    pub strict_nodes: bool,
    /// Folder that holds the Tor Expert Bundle.
    pub bundle_dir: PathBuf,
    /// Start tor when TorTray starts.
    pub auto_start_tor: bool,
}

impl Settings {
    /// Default settings for an application directory and bundle folder.
    pub fn for_app_dir(app_dir: &Path, bundle_dir: PathBuf) -> Self {
        let paths = AppPaths::new(app_dir);
        let lyrebird_path = bundle_dir
            .join("tor")
            .join("pluggable_transports")
            .join("lyrebird.exe");
        Self {
            socks_port: DEFAULT_SOCKS_PORT,
            control_port: DEFAULT_CONTROL_PORT,
            data_dir: paths.default_data_dir(),
            log_level: LogLevel::default(),
            use_bridges: false,
            bridges: Vec::new(),
            lyrebird_path,
            exit_nodes: String::new(),
            strict_nodes: false,
            bundle_dir,
            auto_start_tor: true,
        }
    }

    /// Path of `tor.exe`.
    pub fn tor_exe(&self) -> PathBuf {
        self.bundle_dir.join("tor").join("tor.exe")
    }

    /// Path of `conjure-client.exe`.
    pub fn conjure_exe(&self) -> PathBuf {
        self.bundle_dir
            .join("tor")
            .join("pluggable_transports")
            .join("conjure-client.exe")
    }

    /// Path of the bundled IPv4 GeoIP database.
    pub fn geoip_file(&self) -> PathBuf {
        self.bundle_dir.join("data").join("geoip")
    }

    /// Path of the bundled IPv6 GeoIP database.
    pub fn geoip6_file(&self) -> PathBuf {
        self.bundle_dir.join("data").join("geoip6")
    }

    /// Trimmed, non-empty bridge lines.
    pub fn bridge_lines(&self) -> Vec<String> {
        self.bridges
            .iter()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect()
    }

    /// Check settings before saving or starting tor.
    pub fn validate(&self) -> Result<(), SettingsError> {
        let mut errors = Vec::new();
        if self.socks_port == 0 {
            errors.push("SOCKS port must be between 1 and 65535.".to_string());
        }
        if self.control_port == 0 {
            errors.push("Control port must be between 1 and 65535.".to_string());
        }
        if self.socks_port != 0 && self.socks_port == self.control_port {
            errors.push("SOCKS port and control port must differ.".to_string());
        }
        if self.data_dir.as_os_str().is_empty() {
            errors.push("Data directory is required.".to_string());
        }
        if self.bundle_dir.as_os_str().is_empty() {
            errors.push("Bundle directory is required.".to_string());
        }
        if self.lyrebird_path.as_os_str().is_empty() {
            errors.push("Plug-in path is required.".to_string());
        }
        let bridge_lines = self.bridge_lines();
        errors.extend(bridges::validate_bridge_lines(&bridge_lines));
        if self.use_bridges && bridge_lines.is_empty() {
            errors.push("Add at least one bridge line when Use bridges is on.".to_string());
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(SettingsError::Validation(errors))
        }
    }

    /// Validate and write `config.toml` into `app_dir`.
    pub fn save(&self, app_dir: &Path) -> Result<(), SettingsError> {
        self.validate()?;
        let paths = AppPaths::new(app_dir);
        let text = toml::to_string_pretty(self).map_err(SettingsError::Encode)?;
        torrc::write_atomic(&paths.config_file(), &text).map_err(SettingsError::Write)
    }
}

/// Errors from loading, validating or saving settings.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    /// One or more settings are invalid.
    #[error("Invalid settings: {}", .0.join(" "))]
    Validation(Vec<String>),
    /// The config file could not be read.
    #[error("Could not read config.toml: {0}")]
    Read(io::Error),
    /// The config file could not be parsed.
    #[error("Could not parse config.toml: {0}")]
    Parse(toml::de::Error),
    /// The config file could not be encoded.
    #[error("Could not encode config.toml: {0}")]
    Encode(toml::ser::Error),
    /// The config file could not be written.
    #[error("Could not write config.toml: {0}")]
    Write(io::Error),
    /// The torrc could not be written.
    #[error("Could not write torrc: {0}")]
    Torrc(io::Error),
}

#[derive(Debug, Default, Deserialize)]
struct PartialSettings {
    socks_port: Option<u16>,
    control_port: Option<u16>,
    data_dir: Option<PathBuf>,
    log_level: Option<LogLevel>,
    use_bridges: Option<bool>,
    bridges: Option<Vec<String>>,
    lyrebird_path: Option<PathBuf>,
    exit_nodes: Option<String>,
    strict_nodes: Option<bool>,
    bundle_dir: Option<PathBuf>,
    auto_start_tor: Option<bool>,
}

impl PartialSettings {
    fn apply(self, defaults: Settings) -> Settings {
        let bundle_dir = self.bundle_dir.unwrap_or(defaults.bundle_dir);
        let lyrebird_path = self.lyrebird_path.unwrap_or_else(|| {
            bundle_dir
                .join("tor")
                .join("pluggable_transports")
                .join("lyrebird.exe")
        });
        Settings {
            socks_port: self.socks_port.unwrap_or(defaults.socks_port),
            control_port: self.control_port.unwrap_or(defaults.control_port),
            data_dir: self.data_dir.unwrap_or(defaults.data_dir),
            log_level: self.log_level.unwrap_or(defaults.log_level),
            use_bridges: self.use_bridges.unwrap_or(defaults.use_bridges),
            bridges: self.bridges.unwrap_or(defaults.bridges),
            lyrebird_path,
            exit_nodes: self.exit_nodes.unwrap_or(defaults.exit_nodes),
            strict_nodes: self.strict_nodes.unwrap_or(defaults.strict_nodes),
            bundle_dir,
            auto_start_tor: self.auto_start_tor.unwrap_or(defaults.auto_start_tor),
        }
    }
}

/// Load `config.toml` from `app_dir`; missing fields take default values.
pub fn load(app_dir: &Path, bundle_dir: PathBuf) -> Result<Settings, SettingsError> {
    let paths = AppPaths::new(app_dir);
    let defaults = Settings::for_app_dir(app_dir, bundle_dir);
    let text = match fs::read_to_string(paths.config_file()) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(defaults),
        Err(err) => return Err(SettingsError::Read(err)),
    };
    let partial: PartialSettings = toml::from_str(&text).map_err(SettingsError::Parse)?;
    Ok(partial.apply(defaults))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_app_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tortray-settings-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn sample(app_dir: &Path) -> Settings {
        Settings::for_app_dir(app_dir, PathBuf::from("C:/bundle/vendor"))
    }

    #[test]
    fn defaults_should_use_missing_values() {
        let dir = temp_app_dir("defaults");
        let settings = sample(&dir);
        assert_eq!(settings.socks_port, DEFAULT_SOCKS_PORT);
        assert_eq!(settings.control_port, DEFAULT_CONTROL_PORT);
        assert_eq!(settings.log_level, LogLevel::Notice);
        assert!(!settings.use_bridges);
        assert!(settings.auto_start_tor);
    }

    #[test]
    fn save_and_load_should_round_trip_settings() {
        let dir = temp_app_dir("roundtrip");
        let mut settings = sample(&dir);
        settings.socks_port = 19050;
        settings.control_port = 19151;
        settings.use_bridges = true;
        settings.bridges = vec!["obfs4 192.0.2.1:443 cert=abc iat-mode=0".to_string()];
        settings.exit_nodes = "{us}".to_string();
        settings.strict_nodes = true;
        settings.log_level = LogLevel::Debug;
        settings.save(&dir).expect("settings should save");
        let loaded = load(&dir, PathBuf::from("C:/bundle/vendor")).expect("settings should load");
        assert_eq!(loaded, settings);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_should_fill_missing_fields_from_defaults() {
        let dir = temp_app_dir("partial");
        fs::create_dir_all(&dir).expect("temp dir");
        fs::write(AppPaths::new(&dir).config_file(), "socks_port = 19050\n")
            .expect("write partial config");
        let loaded = load(&dir, PathBuf::from("C:/bundle/vendor")).expect("settings should load");
        assert_eq!(loaded.socks_port, 19050);
        assert_eq!(loaded.control_port, DEFAULT_CONTROL_PORT);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_should_return_defaults_when_file_is_missing() {
        let dir = temp_app_dir("missing");
        let loaded = load(&dir, PathBuf::from("C:/bundle/vendor")).expect("defaults");
        assert_eq!(loaded, sample(&dir));
    }

    #[test]
    fn validate_should_reject_equal_ports() {
        let dir = temp_app_dir("equal");
        let mut settings = sample(&dir);
        settings.control_port = settings.socks_port;
        assert!(matches!(
            settings.validate(),
            Err(SettingsError::Validation(_))
        ));
    }

    #[test]
    fn validate_should_reject_zero_port() {
        let dir = temp_app_dir("zero");
        let mut settings = sample(&dir);
        settings.socks_port = 0;
        assert!(matches!(
            settings.validate(),
            Err(SettingsError::Validation(_))
        ));
    }

    #[test]
    fn validate_should_reject_invalid_bridge_line() {
        let dir = temp_app_dir("bridge");
        let mut settings = sample(&dir);
        settings.bridges = vec!["not a bridge".to_string()];
        assert!(matches!(
            settings.validate(),
            Err(SettingsError::Validation(_))
        ));
    }

    #[test]
    fn validate_should_reject_bridges_on_without_lines() {
        let dir = temp_app_dir("empty-bridges");
        let mut settings = sample(&dir);
        settings.use_bridges = true;
        assert!(matches!(
            settings.validate(),
            Err(SettingsError::Validation(_))
        ));
    }

    #[test]
    fn save_invalid_should_not_write_config() {
        let dir = temp_app_dir("invalid-save");
        let mut settings = sample(&dir);
        settings.control_port = 0;
        let result = settings.save(&dir);
        assert!(result.is_err());
        assert!(!AppPaths::new(&dir).config_file().exists());
    }
}

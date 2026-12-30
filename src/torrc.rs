//! Pure torrc rendering and atomic file writes.

use std::fs;
use std::io;
use std::path::Path;

use crate::bridges::{self, Transport};
use crate::settings::{AppPaths, Settings};

/// Conjure registration URL passed to `conjure-client.exe`.
pub const CONJURE_REGISTER_URL: &str = "https://registration.refraction.network/api";

/// Render the complete torrc text for the given settings.
///
/// Paths use forward slashes and are quoted when they contain white space.
/// Optional lines are omitted when their option is empty or off.
pub fn render(settings: &Settings, paths: &AppPaths) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("SocksPort {}", settings.socks_port));
    lines.push(format!("ControlPort {}", settings.control_port));
    lines.push(format!("DataDirectory {}", quote_path(&settings.data_dir)));
    lines.push(format!(
        "Log {} file {}",
        settings.log_level.as_str(),
        quote_path(&paths.log_file())
    ));
    lines.push("CookieAuthentication 1".to_string());
    lines.push(format!("GeoIPFile {}", quote_path(&settings.geoip_file())));
    lines.push(format!(
        "GeoIPv6File {}",
        quote_path(&settings.geoip6_file())
    ));

    if settings.use_bridges {
        let bridge_lines = settings.bridge_lines();
        lines.push("UseBridges 1".to_string());
        for line in &bridge_lines {
            lines.push(format!("Bridge {line}"));
        }
        let transports: Vec<Transport> = bridge_lines
            .iter()
            .filter_map(|line| bridges::parse_bridge_line(line).ok())
            .collect();
        if transports.iter().any(|t| t.uses_lyrebird()) {
            lines.push(format!(
                "ClientTransportPlugin obfs4,webtunnel,meek_lite,snowflake exec {}",
                quote_path(&settings.lyrebird_path)
            ));
        }
        if transports.contains(&Transport::Conjure) {
            lines.push(format!(
                "ClientTransportPlugin conjure exec {} -registerURL {}",
                quote_path(&settings.conjure_exe()),
                CONJURE_REGISTER_URL
            ));
        }
    }

    let exit_nodes = settings.exit_nodes.trim();
    if !exit_nodes.is_empty() {
        lines.push(format!("ExitNodes {exit_nodes}"));
    }
    if settings.strict_nodes {
        lines.push("StrictNodes 1".to_string());
    }

    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// Write the torrc for `settings` to the application directory.
pub fn write(settings: &Settings, paths: &AppPaths) -> Result<(), io::Error> {
    let text = render(settings, paths);
    write_atomic(&paths.torrc_file(), &text)
}

/// Write `contents` to `path` through a temporary file and a rename.
pub fn write_atomic(path: &Path, contents: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("tmp");
    fs::write(&temp, contents)?;
    fs::rename(&temp, path)
}

fn quote_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.chars().any(char::is_whitespace) {
        format!("\"{text}\"")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_for(app_dir: &str) -> Settings {
        let mut settings = Settings::for_app_dir(
            Path::new(app_dir),
            std::path::PathBuf::from("C:\\Tor Bundle\\vendor"),
        );
        settings.data_dir = std::path::PathBuf::from("C:\\Tor Bundle\\data");
        settings
    }

    #[test]
    fn render_should_write_ports_paths_and_auth_lines() {
        let settings = settings_for("C:/Users/Test/AppData/Roaming/TorTray");
        let paths = AppPaths::new("C:/Users/Test/AppData/Roaming/TorTray");
        let text = render(&settings, &paths);
        assert!(text.contains("SocksPort 9050\n"));
        assert!(text.contains("ControlPort 9151\n"));
        assert!(text.contains("DataDirectory \"C:/Tor Bundle/data\"\n"));
        assert!(
            text.contains("Log notice file C:/Users/Test/AppData/Roaming/TorTray/logs/tor.log\n")
        );
        assert!(text.contains("CookieAuthentication 1\n"));
        assert!(text.contains("GeoIPFile \"C:/Tor Bundle/vendor/data/geoip\"\n"));
        assert!(text.contains("GeoIPv6File \"C:/Tor Bundle/vendor/data/geoip6\"\n"));
    }

    #[test]
    fn render_should_omit_bridge_lines_when_bridges_are_off() {
        let mut settings = settings_for("C:/tt");
        settings.bridges = vec!["obfs4 192.0.2.1:443 cert=abc iat-mode=0".to_string()];
        let paths = AppPaths::new("C:/tt");
        let text = render(&settings, &paths);
        assert!(!text.contains("UseBridges"));
        assert!(!text.contains("Bridge obfs4"));
        assert!(!text.contains("ClientTransportPlugin"));
    }

    #[test]
    fn render_should_write_bridges_and_lyrebird_plugin_when_bridges_are_on() {
        let mut settings = settings_for("C:/tt");
        settings.use_bridges = true;
        settings.bridges = vec![
            "obfs4 192.0.2.1:443 cert=abc iat-mode=0".to_string(),
            "snowflake 192.0.2.3:80 fingerprint=abc".to_string(),
        ];
        let paths = AppPaths::new("C:/tt");
        let text = render(&settings, &paths);
        assert!(text.contains("UseBridges 1\n"));
        assert!(text.contains("Bridge obfs4 192.0.2.1:443 cert=abc iat-mode=0\n"));
        assert!(text.contains("Bridge snowflake 192.0.2.3:80 fingerprint=abc\n"));
        assert!(text.contains(
            "ClientTransportPlugin obfs4,webtunnel,meek_lite,snowflake exec \"C:/Tor Bundle/vendor/tor/pluggable_transports/lyrebird.exe\"\n"
        ));
        assert!(!text.contains("ClientTransportPlugin conjure"));
    }

    #[test]
    fn render_should_write_conjure_plugin_when_conjure_bridge_is_present() {
        let mut settings = settings_for("C:/tt");
        settings.use_bridges = true;
        settings.bridges = vec!["conjure 192.0.2.9:443 url=https://example.test".to_string()];
        let paths = AppPaths::new("C:/tt");
        let text = render(&settings, &paths);
        assert!(text.contains(&format!(
            "ClientTransportPlugin conjure exec \"C:/Tor Bundle/vendor/tor/pluggable_transports/conjure-client.exe\" -registerURL {CONJURE_REGISTER_URL}\n"
        )));
        assert!(!text.contains("lyrebird.exe"));
    }

    #[test]
    fn render_should_quote_paths_with_spaces_and_use_forward_slashes() {
        let mut settings = settings_for("C:/tt");
        settings.lyrebird_path =
            std::path::PathBuf::from("C:\\Program Files\\Tor Tools\\lyrebird.exe");
        settings.use_bridges = true;
        settings.bridges = vec!["obfs4 192.0.2.1:443 cert=abc iat-mode=0".to_string()];
        let paths = AppPaths::new("C:/tt");
        let text = render(&settings, &paths);
        assert!(text.contains("\"C:/Program Files/Tor Tools/lyrebird.exe\""));
    }

    #[test]
    fn render_should_write_exit_nodes_and_strict_nodes_when_set() {
        let mut settings = settings_for("C:/tt");
        settings.exit_nodes = "{us},{ca}".to_string();
        settings.strict_nodes = true;
        let paths = AppPaths::new("C:/tt");
        let text = render(&settings, &paths);
        assert!(text.contains("ExitNodes {us},{ca}\n"));
        assert!(text.contains("StrictNodes 1\n"));
    }

    #[test]
    fn render_should_omit_exit_nodes_and_strict_nodes_when_empty() {
        let mut settings = settings_for("C:/tt");
        settings.exit_nodes = "  ".to_string();
        settings.strict_nodes = false;
        let paths = AppPaths::new("C:/tt");
        let text = render(&settings, &paths);
        assert!(!text.contains("ExitNodes"));
        assert!(!text.contains("StrictNodes"));
    }
}

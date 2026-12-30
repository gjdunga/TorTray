//! Bridge line validation, transport detection, deduplication and the
//! Tor Project moat bridge fetch.

use std::fmt;
use std::time::Duration;

use serde_json::Value;

const SETTINGS_URL: &str = "https://bridges.torproject.org/moat/circumvention/settings";
const BUILTIN_URL: &str = "https://bridges.torproject.org/moat/circumvention/builtin";
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);

/// Transport used by a bridge line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// obfs4 via lyrebird.
    Obfs4,
    /// Snowflake via lyrebird.
    Snowflake,
    /// WebTunnel via lyrebird.
    Webtunnel,
    /// meek_lite via lyrebird.
    MeekLite,
    /// Conjure via conjure-client.
    Conjure,
    /// Unobfuscated bridge (`host:port fingerprint`).
    Vanilla,
}

impl Transport {
    /// Lowercase transport name, or `vanilla` for plain bridges.
    pub fn name(self) -> &'static str {
        match self {
            Self::Obfs4 => "obfs4",
            Self::Snowflake => "snowflake",
            Self::Webtunnel => "webtunnel",
            Self::MeekLite => "meek_lite",
            Self::Conjure => "conjure",
            Self::Vanilla => "vanilla",
        }
    }

    /// True when lyrebird provides this transport.
    pub fn uses_lyrebird(self) -> bool {
        matches!(
            self,
            Self::Obfs4 | Self::Snowflake | Self::Webtunnel | Self::MeekLite
        )
    }

    /// True when conjure-client provides this transport.
    pub fn uses_conjure(self) -> bool {
        matches!(self, Self::Conjure)
    }
}

/// Transport picker values for the moat fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchTransport {
    /// obfs4 bridges.
    Obfs4,
    /// Snowflake bridges.
    Snowflake,
    /// WebTunnel bridges.
    Webtunnel,
    /// meek (meek-azure) bridges.
    MeekAzure,
}

impl FetchTransport {
    /// All picker values, in display order.
    pub const ALL: [FetchTransport; 4] = [
        FetchTransport::Obfs4,
        FetchTransport::Snowflake,
        FetchTransport::Webtunnel,
        FetchTransport::MeekAzure,
    ];

    /// Key used by the moat builtin list and the settings `bridges.type`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Obfs4 => "obfs4",
            Self::Snowflake => "snowflake",
            Self::Webtunnel => "webtunnel",
            Self::MeekAzure => "meek-azure",
        }
    }
}

impl fmt::Display for FetchTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

/// Reason a bridge line is not valid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BridgeError {
    /// The line is empty.
    #[error("line is empty")]
    Empty,
    /// The line is a comment.
    #[error("comment lines are not bridge lines")]
    Comment,
    /// The first token is neither a known transport nor `host:port`.
    #[error("line must start with a known transport or host:port")]
    UnknownFormat,
    /// A transport token is not followed by an endpoint.
    #[error("missing host:port after the transport")]
    MissingEndpoint,
    /// The endpoint is not `host:port` with a port from 1 to 65535.
    #[error("endpoint must be host:port with a port from 1 to 65535")]
    BadEndpoint,
}

/// Error from fetching bridges from the Tor Project service.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BridgeFetchError {
    /// The HTTP request failed.
    #[error("could not reach the bridge service: {0}")]
    Http(String),
    /// The reply could not be parsed.
    #[error("could not read the bridge reply: {0}")]
    Parse(String),
    /// No bridges were returned for the transport.
    #[error("no {0} bridges were returned")]
    Empty(String),
}

/// Parse one bridge line and return its transport.
pub fn parse_bridge_line(line: &str) -> Result<Transport, BridgeError> {
    let line = line.trim();
    if line.is_empty() {
        return Err(BridgeError::Empty);
    }
    if line.starts_with('#') {
        return Err(BridgeError::Comment);
    }
    let mut tokens = line.split_whitespace();
    let first = tokens.next().ok_or(BridgeError::Empty)?;
    let transport = match first.to_ascii_lowercase().as_str() {
        "obfs4" => Some(Transport::Obfs4),
        "snowflake" => Some(Transport::Snowflake),
        "webtunnel" => Some(Transport::Webtunnel),
        "meek_lite" => Some(Transport::MeekLite),
        "conjure" => Some(Transport::Conjure),
        _ => None,
    };
    match transport {
        Some(transport) => {
            let endpoint = tokens.next().ok_or(BridgeError::MissingEndpoint)?;
            if is_host_port(endpoint) {
                Ok(transport)
            } else {
                Err(BridgeError::BadEndpoint)
            }
        }
        None => {
            if is_host_port(first) {
                Ok(Transport::Vanilla)
            } else {
                Err(BridgeError::UnknownFormat)
            }
        }
    }
}

/// Validate a list of bridge lines and return numbered error messages.
pub fn validate_bridge_lines(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            parse_bridge_line(line)
                .err()
                .map(|err| format!("Bridge line {}: {err}.", index + 1))
        })
        .collect()
}

/// Split bridge text into trimmed, non-empty lines.
pub fn split_bridge_text(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// Append `new` lines to `existing`, skipping exact duplicates (after trim).
/// Returns the number of lines added.
pub fn append_unique(existing: &mut Vec<String>, new: &[String]) -> usize {
    let mut added = 0;
    for line in new {
        let line = line.trim();
        if line.is_empty() || existing.iter().any(|have| have.trim() == line) {
            continue;
        }
        existing.push(line.to_string());
        added += 1;
    }
    added
}

/// Merge fetched bridge lines into a bridge text box, removing duplicates.
pub fn merge_into_text(existing_text: &str, new: &[String]) -> (String, usize) {
    let mut lines = split_bridge_text(existing_text);
    let added = append_unique(&mut lines, new);
    (lines.join("\n"), added)
}

fn is_host_port(token: &str) -> bool {
    let Some((host, port)) = token.rsplit_once(':') else {
        return false;
    };
    if host.is_empty() {
        return false;
    }
    match port.parse::<u16>() {
        Ok(port) => port != 0,
        Err(_) => false,
    }
}

/// Parse the `settings` reply of the moat endpoint and select one transport.
pub fn parse_moat_settings(
    json: &str,
    transport_key: &str,
) -> Result<Vec<String>, BridgeFetchError> {
    let root: Value =
        serde_json::from_str(json).map_err(|err| BridgeFetchError::Parse(err.to_string()))?;
    let mut lines = Vec::new();
    let Some(settings) = root.get("settings").and_then(Value::as_array) else {
        return Ok(lines);
    };
    for setting in settings {
        let Some(bridge_value) = setting.get("bridges") else {
            continue;
        };
        let blocks: Vec<&Value> = match bridge_value {
            Value::Array(items) => items.iter().collect(),
            Value::Object(_) => vec![bridge_value],
            _ => Vec::new(),
        };
        for block in blocks {
            let kind = block.get("type").and_then(Value::as_str);
            if kind != Some(transport_key) {
                continue;
            }
            if let Some(strings) = block.get("bridge_strings").and_then(Value::as_array) {
                lines.extend(strings.iter().filter_map(Value::as_str).map(str::to_string));
            }
        }
    }
    Ok(lines)
}

/// Parse the `builtin` reply of the moat endpoint for one transport key.
pub fn parse_moat_builtin(
    json: &str,
    transport_key: &str,
) -> Result<Vec<String>, BridgeFetchError> {
    let root: Value =
        serde_json::from_str(json).map_err(|err| BridgeFetchError::Parse(err.to_string()))?;
    let pick = |key: &str| -> Vec<String> {
        root.get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut lines = pick(transport_key);
    if lines.is_empty() && transport_key == "meek-azure" {
        lines = pick("meek");
    }
    Ok(lines)
}

/// Fetches bridge lines for a transport (real network in production, fake in tests).
pub trait BridgeFetcher: Send + Sync {
    /// Return bridge lines for `transport`, or an error message for the window.
    fn fetch(&self, transport: FetchTransport) -> Result<Vec<String>, BridgeFetchError>;
}

/// Real fetcher: moat settings endpoint first, then the builtin list.
pub struct MoatFetcher;

impl BridgeFetcher for MoatFetcher {
    fn fetch(&self, transport: FetchTransport) -> Result<Vec<String>, BridgeFetchError> {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(HTTP_TIMEOUT))
            .build();
        let agent = ureq::Agent::new_with_config(config);
        let key = transport.key();
        if let Ok(lines) = fetch_settings(&agent, key)
            && !lines.is_empty()
        {
            return Ok(lines);
        }
        let mut response = agent
            .get(BUILTIN_URL)
            .header("Accept", "application/json")
            .call()
            .map_err(|err| BridgeFetchError::Http(err.to_string()))?;
        if !response.status().is_success() {
            return Err(BridgeFetchError::Http(format!(
                "HTTP {}",
                response.status()
            )));
        }
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|err| BridgeFetchError::Http(err.to_string()))?;
        let lines = parse_moat_builtin(&text, key)?;
        if lines.is_empty() {
            return Err(BridgeFetchError::Empty(key.to_string()));
        }
        Ok(lines)
    }
}

fn fetch_settings(agent: &ureq::Agent, key: &str) -> Result<Vec<String>, BridgeFetchError> {
    let mut response = agent
        .post(SETTINGS_URL)
        .header("Content-Type", "application/vnd.api+json")
        .header("Accept", "application/json")
        .send("{}")
        .map_err(|err| BridgeFetchError::Http(err.to_string()))?;
    if !response.status().is_success() {
        return Err(BridgeFetchError::Http(format!(
            "HTTP {}",
            response.status()
        )));
    }
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|err| BridgeFetchError::Http(err.to_string()))?;
    parse_moat_settings(&text, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obfs4_line_should_be_valid_with_obfs4_transport() {
        let line = "obfs4 192.0.2.1:443 cert=abc iat-mode=0";
        assert_eq!(parse_bridge_line(line), Ok(Transport::Obfs4));
    }

    #[test]
    fn snowflake_line_should_be_valid_with_snowflake_transport() {
        let line = "snowflake 192.0.2.1:80 fingerprint=abc url=https://x.test";
        assert_eq!(parse_bridge_line(line), Ok(Transport::Snowflake));
    }

    #[test]
    fn webtunnel_line_should_be_valid_with_webtunnel_transport() {
        let line = "webtunnel [2001:db8::1]:443 url=https://x.test ver=0.0.1";
        assert_eq!(parse_bridge_line(line), Ok(Transport::Webtunnel));
    }

    #[test]
    fn meek_lite_line_should_be_valid_with_meek_lite_transport() {
        let line = "meek_lite 192.0.2.20:80 url=https://x.test front=www.example.test";
        assert_eq!(parse_bridge_line(line), Ok(Transport::MeekLite));
        assert!(Transport::MeekLite.uses_lyrebird());
    }

    #[test]
    fn conjure_line_should_be_valid_with_conjure_transport() {
        let line = "conjure 192.0.2.9:443 url=https://x.test";
        assert_eq!(parse_bridge_line(line), Ok(Transport::Conjure));
        assert!(Transport::Conjure.uses_conjure());
    }

    #[test]
    fn vanilla_line_should_be_valid_with_vanilla_transport() {
        let line = "192.0.2.5:9001 0123456789ABCDEF";
        assert_eq!(parse_bridge_line(line), Ok(Transport::Vanilla));
    }

    #[test]
    fn empty_line_should_be_rejected() {
        assert_eq!(parse_bridge_line("   "), Err(BridgeError::Empty));
    }

    #[test]
    fn comment_line_should_be_rejected() {
        assert_eq!(
            parse_bridge_line("# obfs4 192.0.2.1:443"),
            Err(BridgeError::Comment)
        );
    }

    #[test]
    fn unknown_transport_should_be_rejected() {
        assert_eq!(
            parse_bridge_line("magic 192.0.2.1:443"),
            Err(BridgeError::UnknownFormat)
        );
    }

    #[test]
    fn transport_without_endpoint_should_be_rejected() {
        assert_eq!(
            parse_bridge_line("obfs4"),
            Err(BridgeError::MissingEndpoint)
        );
    }

    #[test]
    fn bad_port_should_be_rejected() {
        assert_eq!(
            parse_bridge_line("obfs4 192.0.2.1:0 cert=abc"),
            Err(BridgeError::BadEndpoint)
        );
    }

    #[test]
    fn validate_should_return_numbered_messages() {
        let lines = vec![
            "obfs4 192.0.2.1:443 cert=abc".to_string(),
            "# comment".to_string(),
        ];
        let errors = validate_bridge_lines(&lines);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].starts_with("Bridge line 2:"));
    }

    #[test]
    fn split_text_should_trim_and_drop_blank_lines() {
        let lines =
            split_bridge_text("  obfs4 192.0.2.1:443 cert=abc \n\n snowflake 192.0.2.2:80 \n");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "obfs4 192.0.2.1:443 cert=abc");
    }

    #[test]
    fn append_unique_should_skip_exact_duplicates() {
        let mut existing = vec!["obfs4 192.0.2.1:443 cert=abc".to_string()];
        let new = vec![
            "obfs4 192.0.2.1:443 cert=abc".to_string(),
            "obfs4 192.0.2.2:443 cert=def".to_string(),
            "obfs4 192.0.2.2:443 cert=def".to_string(),
        ];
        let added = append_unique(&mut existing, &new);
        assert_eq!(added, 1);
        assert_eq!(existing.len(), 2);
    }

    #[test]
    fn merge_into_text_should_keep_existing_lines() {
        let (text, added) = merge_into_text(
            "obfs4 192.0.2.1:443 cert=abc",
            &[
                "obfs4 192.0.2.1:443 cert=abc".to_string(),
                "snowflake 192.0.2.2:80 fingerprint=x".to_string(),
            ],
        );
        assert_eq!(added, 1);
        assert_eq!(
            text,
            "obfs4 192.0.2.1:443 cert=abc\nsnowflake 192.0.2.2:80 fingerprint=x"
        );
    }

    #[test]
    fn moat_settings_should_select_matching_transport() {
        let json = r#"{"settings":[{"country":"cn","bridges":{"type":"webtunnel","bridge_strings":["webtunnel 192.0.2.1:443 url=https://x.test"]}},{"bridges":{"type":"obfs4","bridge_strings":["obfs4 192.0.2.2:443 cert=abc"]}}]}"#;
        let lines = parse_moat_settings(json, "webtunnel").expect("parse");
        assert_eq!(lines, vec!["webtunnel 192.0.2.1:443 url=https://x.test"]);
    }

    #[test]
    fn moat_settings_should_return_empty_when_no_entries() {
        let lines =
            parse_moat_settings(r#"{"settings":[],"country":"us"}"#, "obfs4").expect("parse");
        assert!(lines.is_empty());
    }

    #[test]
    fn moat_builtin_should_read_transport_key() {
        let json = r#"{"meek":["meek_lite 192.0.2.20:80 url=https://a.test"],"obfs4":["obfs4 192.0.2.2:443 cert=abc"],"snowflake":["snowflake 192.0.2.3:80"]}"#;
        let lines = parse_moat_builtin(json, "obfs4").expect("parse");
        assert_eq!(lines, vec!["obfs4 192.0.2.2:443 cert=abc"]);
    }

    #[test]
    fn moat_builtin_should_fall_back_to_meek_key_for_meek_azure() {
        let json = r#"{"meek":["meek_lite 192.0.2.20:80 url=https://a.test"]}"#;
        let lines = parse_moat_builtin(json, "meek-azure").expect("parse");
        assert_eq!(lines, vec!["meek_lite 192.0.2.20:80 url=https://a.test"]);
    }

    #[test]
    fn moat_builtin_should_reject_bad_json() {
        assert!(matches!(
            parse_moat_builtin("not json", "obfs4"),
            Err(BridgeFetchError::Parse(_))
        ));
    }
}

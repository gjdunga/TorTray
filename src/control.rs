//! Tor control-port client (cookie auth) and reply parsing.

use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// Bootstrap phase reported by the control port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootstrapPhase {
    /// Tor is alive but has not reported a phase yet.
    Starting,
    /// Tor is bootstrapping and has made `percent` progress.
    Bootstrapping(u8),
    /// `TAG=done`: tor is connected.
    Connected,
}

/// Values read from the control port in one poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlReport {
    /// Parsed bootstrap phase.
    pub bootstrap: BootstrapPhase,
    /// True when `status/circuit-established` is `1`.
    pub circuit_established: bool,
    /// Tor version string.
    pub version: String,
}

/// Errors from the control port.
#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    /// Connection or socket I/O failed.
    #[error("control connection failed: {0}")]
    Io(#[from] io::Error),
    /// The cookie was rejected.
    #[error("control authentication failed: {0}")]
    Auth(String),
    /// The reply did not match the control protocol.
    #[error("control protocol error: {0}")]
    Protocol(String),
}

/// Client that reads a status report from the tor control port.
pub trait ControlClient: Send {
    /// Connect, authenticate with the cookie in `data_dir` and read status.
    fn query(&mut self, control_port: u16, data_dir: &Path) -> Result<ControlReport, ControlError>;
}

/// Real control client over TCP.
pub struct RealControlClient;

impl ControlClient for RealControlClient {
    fn query(&mut self, control_port: u16, data_dir: &Path) -> Result<ControlReport, ControlError> {
        query_control(control_port, data_dir)
    }
}

/// Query the control port on 127.0.0.1 with cookie authentication.
pub fn query_control(control_port: u16, data_dir: &Path) -> Result<ControlReport, ControlError> {
    let addr = SocketAddr::from(([127, 0, 0, 1], control_port));
    let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);

    send_line(&mut writer, "PROTOCOLINFO 1")?;
    let reply = read_reply(&mut reader)?;
    ensure_ok(&reply)?;

    let cookie = fs::read(data_dir.join("control_auth_cookie"))?;
    let cookie_hex = hex_encode(&cookie);
    send_line(&mut writer, &format!("AUTHENTICATE {cookie_hex}"))?;
    let reply = read_reply(&mut reader)?;
    if !reply_final_ok(&reply) {
        return Err(ControlError::Auth(reply.trim().to_string()));
    }

    send_line(
        &mut writer,
        "GETINFO status/bootstrap-phase status/circuit-established version",
    )?;
    let reply = read_reply(&mut reader)?;
    parse_getinfo(&reply)
}

fn send_line(writer: &mut TcpStream, line: &str) -> io::Result<()> {
    writer.write_all(line.as_bytes())?;
    writer.write_all(b"\r\n")?;
    writer.flush()
}

/// Read one control reply: lines until a final line with a space after the code.
pub fn read_reply<R: BufRead>(reader: &mut R) -> io::Result<String> {
    let mut out = String::new();
    loop {
        let mut line = String::new();
        let count = reader.read_line(&mut line)?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "control connection closed",
            ));
        }
        out.push_str(&line);
        let bytes = line.as_bytes();
        if bytes.len() >= 4 && bytes[..3].iter().all(u8::is_ascii_digit) && bytes[3] == b' ' {
            break;
        }
    }
    Ok(out)
}

fn reply_final_ok(reply: &str) -> bool {
    reply
        .lines()
        .last()
        .is_some_and(|line| line.starts_with("250 "))
}

fn ensure_ok(reply: &str) -> Result<(), ControlError> {
    if reply_final_ok(reply) {
        Ok(())
    } else {
        Err(ControlError::Protocol(reply.trim().to_string()))
    }
}

/// Parse a `GETINFO` reply into a control report.
pub fn parse_getinfo(reply: &str) -> Result<ControlReport, ControlError> {
    let mut version = String::new();
    let mut circuit_established = false;
    let mut bootstrap = None;
    for line in reply.lines() {
        let body = if let Some(rest) = line.strip_prefix("250-") {
            rest
        } else if let Some(rest) = line.strip_prefix("250 ") {
            if rest.trim() == "OK" {
                continue;
            }
            rest
        } else {
            return Err(ControlError::Protocol(format!(
                "unexpected reply line: {line}"
            )));
        };
        if let Some(value) = body.strip_prefix("version=") {
            version = value.trim().trim_matches('"').to_string();
        } else if let Some(value) = body.strip_prefix("status/circuit-established=") {
            circuit_established = value.trim() == "1";
        } else if let Some(value) = body.strip_prefix("status/bootstrap-phase=") {
            bootstrap = Some(parse_bootstrap_phase(value));
        }
    }
    let bootstrap = bootstrap
        .ok_or_else(|| ControlError::Protocol("reply has no bootstrap phase".to_string()))?;
    Ok(ControlReport {
        bootstrap,
        circuit_established,
        version,
    })
}

/// Parse a `BOOTSTRAP PROGRESS=n TAG=...` phase value.
pub fn parse_bootstrap_phase(value: &str) -> BootstrapPhase {
    let mut progress: Option<u8> = None;
    let mut tag = "";
    for token in value.split_whitespace() {
        if let Some(rest) = token.strip_prefix("PROGRESS=") {
            progress = rest.parse::<u8>().ok();
        } else if let Some(rest) = token.strip_prefix("TAG=") {
            tag = rest;
        }
    }
    if tag.eq_ignore_ascii_case("done") {
        BootstrapPhase::Connected
    } else if tag.eq_ignore_ascii_case("starting") {
        BootstrapPhase::Starting
    } else if let Some(percent) = progress {
        BootstrapPhase::Bootstrapping(percent)
    } else {
        BootstrapPhase::Starting
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::thread;

    const DONE_REPLY: &str = "250-version=0.4.9.18\n250-status/circuit-established=1\n250-status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=100 TAG=done SUMMARY=\"Done\"\n250 OK\n";

    #[test]
    fn parse_getinfo_should_report_connected_for_done_phase() {
        let report = parse_getinfo(DONE_REPLY).expect("reply should parse");
        assert_eq!(report.bootstrap, BootstrapPhase::Connected);
        assert_eq!(report.version, "0.4.9.18");
        assert!(report.circuit_established);
    }

    #[test]
    fn parse_getinfo_should_report_bootstrapping_percent() {
        let reply = "250-status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=45 TAG=requesting_descriptors SUMMARY=\"Requesting relay descriptors\"\n250-status/circuit-established=0\n250-version=0.4.9.18\n250 OK\n";
        let report = parse_getinfo(reply).expect("reply should parse");
        assert_eq!(report.bootstrap, BootstrapPhase::Bootstrapping(45));
        assert!(!report.circuit_established);
    }

    #[test]
    fn parse_getinfo_should_report_starting_for_starting_tag() {
        let reply = "250-status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=0 TAG=starting SUMMARY=\"Starting\"\n250 OK\n";
        let report = parse_getinfo(reply).expect("reply should parse");
        assert_eq!(report.bootstrap, BootstrapPhase::Starting);
    }

    #[test]
    fn parse_getinfo_should_reject_non_250_reply() {
        assert!(matches!(
            parse_getinfo("515 Bad authentication\n"),
            Err(ControlError::Protocol(_))
        ));
    }

    #[test]
    fn parse_getinfo_should_reject_reply_without_phase() {
        assert!(matches!(
            parse_getinfo("250-version=0.4.9.18\n250 OK\n"),
            Err(ControlError::Protocol(_))
        ));
    }

    fn temp_cookie_dir(tag: &str, cookie: &[u8]) -> std::path::PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("tortray-control-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        fs::write(dir.join("control_auth_cookie"), cookie).expect("cookie");
        dir
    }

    fn spawn_fake_server(cookie_hex: String) -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut writer = stream.try_clone().expect("clone");
            let mut reader = BufReader::new(stream);
            // PROTOCOLINFO
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let _ = writer.write_all(b"250-PROTOCOLINFO 1\r\n250-AUTH METHODS=COOKIE COOKIEFILE=\"x\"\r\n250-VERSION Tor=\"0.4.9.18\"\r\n250 OK\r\n");
            // AUTHENTICATE
            line.clear();
            let _ = reader.read_line(&mut line);
            if line.trim() == format!("AUTHENTICATE {cookie_hex}") {
                let _ = writer.write_all(b"250 OK\r\n");
            } else {
                let _ = writer.write_all(b"515 Bad authentication\r\n");
                return;
            }
            // GETINFO
            line.clear();
            let _ = reader.read_line(&mut line);
            let _ = writer.write_all(DONE_REPLY.as_bytes());
        });
        port
    }

    #[test]
    fn query_control_should_authenticate_with_cookie_and_report_connected() {
        let cookie = [7u8; 32];
        let dir = temp_cookie_dir("ok", &cookie);
        let port = spawn_fake_server(hex_encode(&cookie));
        let report = query_control(port, &dir).expect("control query should work");
        assert_eq!(report.bootstrap, BootstrapPhase::Connected);
        assert_eq!(report.version, "0.4.9.18");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn query_control_should_fail_with_auth_error_for_bad_cookie() {
        let dir = temp_cookie_dir("bad", &[9u8; 32]);
        let port = spawn_fake_server(hex_encode(&[1u8; 32]));
        let result = query_control(port, &dir);
        assert!(matches!(result, Err(ControlError::Auth(_))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn query_control_should_fail_when_port_is_closed() {
        let dir = temp_cookie_dir("closed", &[3u8; 32]);
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        let result = query_control(port, &dir);
        assert!(matches!(result, Err(ControlError::Io(_))));
        let _ = fs::remove_dir_all(&dir);
    }
}

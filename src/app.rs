//! Application core: tor lifecycle, settings persistence, status polling.
//!
//! The tray and the window call this facade only. It is generic over the
//! process launcher, control client, autostart helper and bridge fetcher so
//! that lifecycle rules can be tested with fakes.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crate::bridges::{BridgeFetcher, FetchTransport};
use crate::control::{BootstrapPhase, ControlClient};
use crate::process::{LaunchSpec, ProcessHandle, ProcessLauncher};
use crate::settings::{AppPaths, Settings, SettingsError};
use crate::startup::Autostart;
use crate::torrc;

/// Maximum number of automatic restarts in [`RESTART_WINDOW`].
pub const MAX_RESTARTS: usize = 3;
/// Window in which crashes count toward [`MAX_RESTARTS`].
pub const RESTART_WINDOW: Duration = Duration::from_secs(60);
/// Time the control port may fail while tor is alive before the state is Failed.
pub const CONTROL_FAILURE_GRACE: Duration = Duration::from_secs(30);
/// Number of log lines shown in the window.
pub const LOG_TAIL_LINES: usize = 100;

/// Tor state shown in the tray and the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TorState {
    /// No tor process.
    Stopped,
    /// Process is running, control port is not answering yet.
    Starting,
    /// Bootstrapping, with percent progress.
    Bootstrapping(u8),
    /// Tor bootstrapped (`TAG=done`).
    Connected,
    /// Crash limit reached, process error, or control failure.
    Failed(String),
}

impl TorState {
    /// Short text for the tray and window.
    pub fn label(&self) -> String {
        match self {
            Self::Stopped => "Stopped".to_string(),
            Self::Starting => "Starting".to_string(),
            Self::Bootstrapping(percent) => format!("Bootstrapping {percent}%"),
            Self::Connected => "Connected".to_string(),
            Self::Failed(reason) => format!("Failed: {reason}"),
        }
    }
}

/// Read-only view of the core for the tray and window.
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// Tor state.
    pub state: TorState,
    /// True while a tor process started by TorTray is alive.
    pub running: bool,
    /// Tor version reported by the control port.
    pub version: Option<String>,
    /// Saved settings.
    pub settings: Settings,
    /// "Start with Windows" state.
    pub autostart: bool,
    /// Transport being fetched, if a fetch is in progress.
    pub fetching: Option<FetchTransport>,
    /// Last action message.
    pub message: Option<String>,
}

/// Core state machine shared by the tray, the window and the poll thread.
pub struct AppCore<L, C, A, F>
where
    L: ProcessLauncher,
    C: ControlClient,
    A: Autostart,
    F: BridgeFetcher + 'static,
{
    paths: AppPaths,
    launcher: L,
    control: C,
    autostart: A,
    fetcher: Arc<F>,
    settings: Settings,
    state: TorState,
    version: Option<String>,
    process: Option<L::Handle>,
    restart_times: Vec<Instant>,
    control_ok_seen: bool,
    control_fail_since: Option<Instant>,
    autostart_enabled: bool,
    fetching: Option<FetchTransport>,
    fetch_rx: Option<Receiver<Result<Vec<String>, String>>>,
    fetch_result: Option<Result<Vec<String>, String>>,
    message: Option<String>,
}

impl<L, C, A, F> AppCore<L, C, A, F>
where
    L: ProcessLauncher,
    C: ControlClient,
    A: Autostart,
    F: BridgeFetcher + 'static,
{
    /// Build the core from paths, saved settings and the real or fake services.
    pub fn new(
        paths: AppPaths,
        settings: Settings,
        launcher: L,
        control: C,
        autostart: A,
        fetcher: Arc<F>,
    ) -> Self {
        let autostart_enabled = autostart.is_enabled().unwrap_or(false);
        Self {
            paths,
            launcher,
            control,
            autostart,
            fetcher,
            settings,
            state: TorState::Stopped,
            version: None,
            process: None,
            restart_times: Vec::new(),
            control_ok_seen: false,
            control_fail_since: None,
            autostart_enabled,
            fetching: None,
            fetch_rx: None,
            fetch_result: None,
            message: None,
        }
    }

    /// Snapshot for the tray and window.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            state: self.state.clone(),
            running: self.process.is_some(),
            version: self.version.clone(),
            settings: self.settings.clone(),
            autostart: self.autostart_enabled,
            fetching: self.fetching,
            message: self.message.clone(),
        }
    }

    /// Current saved settings.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Current tor state.
    pub fn state(&self) -> &TorState {
        &self.state
    }

    /// Set the last action message (for example a config load error).
    pub fn set_message(&mut self, message: impl Into<String>) {
        self.message = Some(message.into());
    }

    /// Start tor. Writes the torrc first. Does nothing when tor is already running.
    pub fn start(&mut self) {
        if self.process.is_some() {
            return;
        }
        self.restart_times.clear();
        self.control_ok_seen = false;
        self.control_fail_since = None;
        self.version = None;
        self.launch();
    }

    /// Stop tor and clear the crash budget. Stop is always intentional.
    pub fn stop(&mut self) {
        self.stop_process();
        self.state = TorState::Stopped;
        self.restart_times.clear();
    }

    /// Restart tor when it is running.
    pub fn restart(&mut self) {
        if self.process.is_none() {
            return;
        }
        self.stop_process();
        self.restart_times.clear();
        self.launch();
    }

    /// Validate, write `config.toml` and the torrc, and restart tor when running.
    pub fn save(&mut self, settings: Settings) -> Result<(), SettingsError> {
        settings.validate()?;
        settings.save(self.paths.dir())?;
        let was_running = self.process.is_some();
        self.settings = settings;
        if let Err(err) = torrc::write(&self.settings, &self.paths) {
            let message = format!("Could not write torrc: {err}");
            self.message = Some(message);
            return Err(SettingsError::Torrc(err));
        }
        self.message = Some("Settings saved.".to_string());
        if was_running {
            self.restart();
        }
        Ok(())
    }

    /// Turn bridges on or off through the same save path as the window.
    pub fn toggle_bridges(&mut self, enabled: bool) -> Result<(), SettingsError> {
        let mut next = self.settings.clone();
        next.use_bridges = enabled;
        self.save(next)
    }

    /// Turn "Start with Windows" on or off.
    pub fn set_autostart(&mut self, enabled: bool) {
        match self.autostart.set_enabled(enabled) {
            Ok(()) => {
                self.autostart_enabled = enabled;
                self.message = Some(if enabled {
                    "Start with Windows is on.".to_string()
                } else {
                    "Start with Windows is off.".to_string()
                });
            }
            Err(err) => {
                self.message = Some(err.to_string());
            }
        }
    }

    /// Start a background fetch of bridges for `transport`.
    pub fn fetch_bridges(&mut self, transport: FetchTransport) {
        if self.fetching.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let fetcher = Arc::clone(&self.fetcher);
        std::thread::spawn(move || {
            let result = fetcher.fetch(transport).map_err(|err| err.to_string());
            let _ = tx.send(result);
        });
        self.fetching = Some(transport);
        self.fetch_rx = Some(rx);
        self.fetch_result = None;
        self.message = Some(format!("Fetching {} bridges...", transport.key()));
    }

    /// Take a completed bridge fetch result, if any.
    pub fn take_fetch_result(&mut self) -> Option<Result<Vec<String>, String>> {
        self.fetch_result.take()
    }

    /// Stop tor (only the process this tray started) before exit.
    pub fn quit(&mut self) {
        self.stop_process();
        self.state = TorState::Stopped;
    }

    /// Poll the process and the control port. `now` is explicit for tests.
    pub fn poll_status_at(&mut self, now: Instant) {
        self.drain_fetch();
        let Some(alive) = self.process.as_mut().map(|handle| handle.is_running()) else {
            return;
        };
        if !alive {
            self.process = None;
            self.version = None;
            self.control_ok_seen = false;
            self.control_fail_since = None;
            self.handle_unexpected_exit(now);
            return;
        }
        let result = self
            .control
            .query(self.settings.control_port, &self.settings.data_dir);
        match result {
            Ok(report) => {
                self.control_ok_seen = true;
                self.control_fail_since = None;
                if !report.version.is_empty() {
                    self.version = Some(report.version);
                }
                self.state = match report.bootstrap {
                    BootstrapPhase::Connected => TorState::Connected,
                    BootstrapPhase::Bootstrapping(percent) => TorState::Bootstrapping(percent),
                    BootstrapPhase::Starting => TorState::Starting,
                };
            }
            Err(err) => {
                let since = *self.control_fail_since.get_or_insert(now);
                if now.saturating_duration_since(since) >= CONTROL_FAILURE_GRACE {
                    self.state = TorState::Failed(err.to_string());
                } else if !self.control_ok_seen {
                    self.state = TorState::Starting;
                }
            }
        }
    }

    fn stop_process(&mut self) {
        if let Some(mut handle) = self.process.take() {
            handle.kill();
        }
        self.version = None;
        self.control_ok_seen = false;
        self.control_fail_since = None;
    }

    fn launch(&mut self) {
        if let Err(err) = torrc::write(&self.settings, &self.paths) {
            let message = format!("Could not write torrc: {err}");
            self.state = TorState::Failed(message.clone());
            self.message = Some(message);
            return;
        }
        let spec = LaunchSpec {
            program: self.settings.tor_exe(),
            args: vec![
                "-f".to_string(),
                self.paths.torrc_file().to_string_lossy().into_owned(),
            ],
            cwd: self.paths.dir().to_path_buf(),
            stdout_log: self.paths.log_file(),
        };
        match self.launcher.launch(&spec) {
            Ok(handle) => {
                self.process = Some(handle);
                self.state = TorState::Starting;
                self.version = None;
                self.control_ok_seen = false;
                self.control_fail_since = None;
            }
            Err(err) => {
                self.process = None;
                let message = err.to_string();
                self.state = TorState::Failed(message.clone());
                self.message = Some(message);
            }
        }
    }

    fn handle_unexpected_exit(&mut self, now: Instant) {
        self.restart_times
            .retain(|time| now.saturating_duration_since(*time) < RESTART_WINDOW);
        if self.restart_times.len() >= MAX_RESTARTS {
            let message = format!(
                "tor exited {MAX_RESTARTS} times within {} seconds; not restarting",
                RESTART_WINDOW.as_secs()
            );
            self.state = TorState::Failed(message.clone());
            self.message = Some(message);
            return;
        }
        self.restart_times.push(now);
        self.launch();
    }

    fn drain_fetch(&mut self) {
        let Some(received) = self.fetch_rx.as_ref().map(Receiver::try_recv) else {
            return;
        };
        match received {
            Ok(result) => {
                self.fetch_rx = None;
                self.fetching = None;
                if let Err(err) = &result {
                    self.message = Some(err.clone());
                }
                self.fetch_result = Some(result);
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.fetch_rx = None;
                self.fetching = None;
                let err = "bridge fetch stopped".to_string();
                self.message = Some(err.clone());
                self.fetch_result = Some(Err(err));
            }
        }
    }
}

/// Real application core with the Windows implementations.
pub type RealApp = AppCore<
    crate::process::RealLauncher,
    crate::control::RealControlClient,
    crate::startup::WindowsAutostart,
    crate::bridges::MoatFetcher,
>;

/// Read the last `max_lines` lines of the tor log file. Missing files give an empty list.
pub fn read_log_tail(path: &Path, max_lines: usize) -> Vec<String> {
    const MAX_BYTES: u64 = 64 * 1024;
    let Ok(metadata) = std::fs::metadata(path) else {
        return Vec::new();
    };
    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let len = metadata.len();
    if len > MAX_BYTES && file.seek(SeekFrom::Start(len - MAX_BYTES)).is_err() {
        return Vec::new();
    }
    let mut buffer = Vec::new();
    if file.read_to_end(&mut buffer).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buffer);
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    if lines.len() > max_lines {
        lines[lines.len() - max_lines..].to_vec()
    } else {
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{ControlError, ControlReport};
    use crate::process::{ProcessError, ProcessHandle};
    use crate::startup::AutostartError;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    #[derive(Clone, Default)]
    struct FakeShared {
        launches: Arc<Mutex<Vec<PathBuf>>>,
        running: Arc<AtomicBool>,
        kills: Arc<AtomicUsize>,
        fail_launch: Arc<AtomicBool>,
    }

    struct FakeLauncher {
        shared: FakeShared,
    }

    struct FakeHandle {
        shared: FakeShared,
    }

    impl ProcessHandle for FakeHandle {
        fn is_running(&mut self) -> bool {
            self.shared.running.load(Ordering::SeqCst)
        }

        fn kill(&mut self) {
            self.shared.running.store(false, Ordering::SeqCst);
            self.shared.kills.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl ProcessLauncher for FakeLauncher {
        type Handle = FakeHandle;

        fn launch(&mut self, spec: &LaunchSpec) -> Result<FakeHandle, ProcessError> {
            if self.shared.fail_launch.load(Ordering::SeqCst) {
                return Err(ProcessError::MissingProgram(spec.program.clone()));
            }
            self.shared
                .launches
                .lock()
                .expect("launches lock")
                .push(spec.program.clone());
            self.shared.running.store(true, Ordering::SeqCst);
            Ok(FakeHandle {
                shared: self.shared.clone(),
            })
        }
    }

    #[derive(Clone)]
    struct FakeControl {
        inner: Arc<Mutex<FakeControlState>>,
    }

    #[derive(Clone)]
    enum FakeReply {
        Report(ControlReport),
        Error(String),
    }

    struct FakeControlState {
        reply: FakeReply,
    }

    impl Default for FakeControl {
        fn default() -> Self {
            Self {
                inner: Arc::new(Mutex::new(FakeControlState {
                    reply: FakeReply::Report(ControlReport {
                        bootstrap: BootstrapPhase::Connected,
                        circuit_established: true,
                        version: "0.4.9.18".to_string(),
                    }),
                })),
            }
        }
    }

    impl FakeControl {
        fn set_error(&self, message: &str) {
            self.inner.lock().expect("control lock").reply = FakeReply::Error(message.to_string());
        }
    }

    impl ControlClient for FakeControl {
        fn query(&mut self, _port: u16, _data_dir: &Path) -> Result<ControlReport, ControlError> {
            match &self.inner.lock().expect("control lock").reply {
                FakeReply::Report(report) => Ok(report.clone()),
                FakeReply::Error(message) => {
                    Err(ControlError::Io(std::io::Error::other(message.clone())))
                }
            }
        }
    }

    struct FakeAutostart {
        enabled: Arc<AtomicBool>,
    }

    impl Autostart for FakeAutostart {
        fn is_enabled(&self) -> Result<bool, AutostartError> {
            Ok(self.enabled.load(Ordering::SeqCst))
        }

        fn set_enabled(&self, enabled: bool) -> Result<(), AutostartError> {
            self.enabled.store(enabled, Ordering::SeqCst);
            Ok(())
        }
    }

    struct FakeFetcher {
        lines: Vec<String>,
    }

    impl BridgeFetcher for FakeFetcher {
        fn fetch(
            &self,
            _transport: FetchTransport,
        ) -> Result<Vec<String>, crate::bridges::BridgeFetchError> {
            Ok(self.lines.clone())
        }
    }

    type TestCore = AppCore<FakeLauncher, FakeControl, FakeAutostart, FakeFetcher>;

    struct Harness {
        core: TestCore,
        shared: FakeShared,
        control: FakeControl,
        dir: PathBuf,
    }

    impl Harness {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::SeqCst);
            let dir =
                std::env::temp_dir().join(format!("tortray-app-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let shared = FakeShared::default();
            let control = FakeControl::default();
            let settings = Settings::for_app_dir(&dir, dir.join("vendor"));
            let core = AppCore::new(
                AppPaths::new(&dir),
                settings,
                FakeLauncher {
                    shared: shared.clone(),
                },
                control.clone(),
                FakeAutostart {
                    enabled: Arc::new(AtomicBool::new(false)),
                },
                Arc::new(FakeFetcher {
                    lines: vec![
                        "obfs4 192.0.2.1:443 cert=abc iat-mode=0".to_string(),
                        "obfs4 192.0.2.2:443 cert=def iat-mode=0".to_string(),
                    ],
                }),
            );
            Self {
                core,
                shared,
                control,
                dir,
            }
        }

        fn launches(&self) -> usize {
            self.shared.launches.lock().expect("launches lock").len()
        }

        fn simulate_exit(&self) {
            self.shared.running.store(false, Ordering::SeqCst);
        }

        fn config_text(&self) -> String {
            std::fs::read_to_string(AppPaths::new(&self.dir).config_file()).unwrap_or_default()
        }

        fn torrc_text(&self) -> String {
            std::fs::read_to_string(AppPaths::new(&self.dir).torrc_file()).unwrap_or_default()
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn start_should_spawn_tor_write_torrc_and_move_to_starting() {
        let mut h = Harness::new("start");
        h.core.start();
        assert_eq!(h.core.state(), &TorState::Starting);
        assert_eq!(h.launches(), 1);
        assert!(h.torrc_text().contains("SocksPort 9050"));
        assert!(h.core.snapshot().running);
    }

    #[test]
    fn poll_should_move_to_connected_when_control_reports_done() {
        let mut h = Harness::new("connected");
        h.core.start();
        let now = Instant::now();
        h.core.poll_status_at(now);
        assert_eq!(h.core.state(), &TorState::Connected);
        assert_eq!(h.core.snapshot().version.as_deref(), Some("0.4.9.18"));
    }

    #[test]
    fn poll_should_show_bootstrapping_percent() {
        let mut h = Harness::new("bootstrap");
        h.core.start();
        h.control.inner.lock().expect("control lock").reply = FakeReply::Report(ControlReport {
            bootstrap: BootstrapPhase::Bootstrapping(45),
            circuit_established: false,
            version: "0.4.9.18".to_string(),
        });
        h.core.poll_status_at(Instant::now());
        assert_eq!(h.core.state(), &TorState::Bootstrapping(45));
    }

    #[test]
    fn unexpected_exit_should_restart_three_times_then_fail() {
        let mut h = Harness::new("crash");
        let base = Instant::now();
        h.core.start();
        assert_eq!(h.launches(), 1);
        for attempt in 0..3 {
            h.simulate_exit();
            h.core
                .poll_status_at(base + Duration::from_secs(attempt + 1));
            assert_eq!(h.launches(), attempt as usize + 2);
            assert_eq!(h.core.state(), &TorState::Starting);
        }
        h.simulate_exit();
        h.core.poll_status_at(base + Duration::from_secs(10));
        assert_eq!(h.launches(), 4);
        assert!(matches!(h.core.state(), TorState::Failed(_)));
        assert!(!h.core.snapshot().running);
    }

    #[test]
    fn crash_window_should_allow_restart_after_sixty_seconds() {
        let mut h = Harness::new("window");
        let base = Instant::now();
        h.core.start();
        for attempt in 0..3 {
            h.simulate_exit();
            h.core
                .poll_status_at(base + Duration::from_secs(attempt + 1));
        }
        assert_eq!(h.launches(), 4);
        h.simulate_exit();
        h.core.poll_status_at(base + Duration::from_secs(62));
        assert_eq!(h.launches(), 5);
        assert_eq!(h.core.state(), &TorState::Starting);
    }

    #[test]
    fn user_stop_should_not_restart() {
        let mut h = Harness::new("stop");
        h.core.start();
        h.core.stop();
        assert_eq!(h.core.state(), &TorState::Stopped);
        assert_eq!(h.shared.kills.load(Ordering::SeqCst), 1);
        h.core.poll_status_at(Instant::now());
        assert_eq!(h.launches(), 1);
        assert_eq!(h.core.state(), &TorState::Stopped);
        assert!(!h.core.snapshot().running);
    }

    #[test]
    fn save_should_write_config_and_torrc_without_restart_when_stopped() {
        let mut h = Harness::new("save-stopped");
        let mut settings = h.core.settings().clone();
        settings.socks_port = 9999;
        h.core.save(settings).expect("save should work");
        assert!(h.config_text().contains("socks_port = 9999"));
        assert!(h.torrc_text().contains("SocksPort 9999"));
        assert_eq!(h.launches(), 0);
        assert_eq!(h.core.state(), &TorState::Stopped);
    }

    #[test]
    fn save_should_restart_tor_when_running() {
        let mut h = Harness::new("save-running");
        h.core.start();
        let mut settings = h.core.settings().clone();
        settings.socks_port = 9998;
        h.core.save(settings).expect("save should work");
        assert_eq!(h.launches(), 2);
        assert!(h.torrc_text().contains("SocksPort 9998"));
        assert_eq!(h.core.state(), &TorState::Starting);
    }

    #[test]
    fn save_should_reject_invalid_settings_and_keep_old_settings() {
        let mut h = Harness::new("save-invalid");
        let old = h.core.settings().clone();
        let mut bad = old.clone();
        bad.control_port = 0;
        let result = h.core.save(bad);
        assert!(result.is_err());
        assert_eq!(h.core.settings(), &old);
        assert!(!AppPaths::new(&h.dir).config_file().exists());
    }

    #[test]
    fn missing_tor_exe_should_move_to_failed_with_message() {
        let mut h = Harness::new("missing");
        h.shared.fail_launch.store(true, Ordering::SeqCst);
        h.core.start();
        let snapshot = h.core.snapshot();
        assert!(!snapshot.running);
        match snapshot.state {
            TorState::Failed(reason) => assert!(reason.contains("tor.exe")),
            other => panic!("expected Failed, got {other:?}"),
        }
        assert!(snapshot.message.is_some());
    }

    #[test]
    fn toggle_bridges_should_write_torrc_and_restart_when_running() {
        let mut h = Harness::new("toggle");
        let mut settings = h.core.settings().clone();
        settings.bridges = vec!["obfs4 192.0.2.1:443 cert=abc iat-mode=0".to_string()];
        h.core.save(settings).expect("save bridges");
        h.core.start();
        h.core.toggle_bridges(true).expect("toggle should work");
        assert!(h.torrc_text().contains("UseBridges 1"));
        assert!(
            h.torrc_text()
                .contains("Bridge obfs4 192.0.2.1:443 cert=abc iat-mode=0")
        );
        assert!(
            h.torrc_text()
                .contains("ClientTransportPlugin obfs4,webtunnel,meek_lite,snowflake exec")
        );
        assert_eq!(h.launches(), 2);
        assert!(h.core.settings().use_bridges);
    }

    #[test]
    fn toggle_bridges_without_lines_should_fail_and_keep_state() {
        let mut h = Harness::new("toggle-empty");
        let result = h.core.toggle_bridges(true);
        assert!(result.is_err());
        assert!(!h.core.settings().use_bridges);
    }

    #[test]
    fn control_failure_should_show_starting_then_failed_after_grace() {
        let mut h = Harness::new("control-fail");
        let base = Instant::now();
        h.core.start();
        h.control.set_error("boom");
        h.core.poll_status_at(base);
        assert_eq!(h.core.state(), &TorState::Starting);
        h.core.poll_status_at(base + Duration::from_secs(29));
        assert_eq!(h.core.state(), &TorState::Starting);
        h.core.poll_status_at(base + Duration::from_secs(31));
        assert!(matches!(h.core.state(), TorState::Failed(_)));
        assert!(h.core.snapshot().running);
    }

    #[test]
    fn set_autostart_should_update_snapshot() {
        let mut h = Harness::new("autostart");
        h.core.set_autostart(true);
        assert!(h.core.snapshot().autostart);
        h.core.set_autostart(false);
        assert!(!h.core.snapshot().autostart);
    }

    #[test]
    fn fetch_bridges_should_deliver_lines_to_taker() {
        let mut h = Harness::new("fetch");
        h.core.fetch_bridges(FetchTransport::Obfs4);
        assert_eq!(h.core.snapshot().fetching, Some(FetchTransport::Obfs4));
        let mut result = None;
        for _ in 0..200 {
            h.core.poll_status_at(Instant::now());
            if let Some(value) = h.core.take_fetch_result() {
                result = Some(value);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let lines = result
            .expect("fetch should finish")
            .expect("fetch should work");
        assert_eq!(lines.len(), 2);
        assert_eq!(h.core.snapshot().fetching, None);
    }

    #[test]
    fn read_log_tail_should_return_last_lines() {
        let h = Harness::new("logtail");
        std::fs::create_dir_all(&h.dir).expect("temp dir");
        let path = h.dir.join("tor.log");
        std::fs::write(&path, "one\ntwo\nthree\n").expect("write log");
        let tail = read_log_tail(&path, 2);
        assert_eq!(tail, vec!["two".to_string(), "three".to_string()]);
    }
}

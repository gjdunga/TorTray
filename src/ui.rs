//! egui settings window and the app driver that links the tray with the core.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use eframe::egui;
use tortray::app::{LOG_TAIL_LINES, RealApp, Snapshot, TorState, read_log_tail};
use tortray::bridges::{self, FetchTransport};
use tortray::settings::{AppPaths, LogLevel, Settings, SettingsError};

use crate::tray::{Tray, TrayAction};

const LOG_REFRESH: Duration = Duration::from_secs(1);

/// Editable copy of the settings shown in the window.
struct Draft {
    settings: Settings,
    bridge_text: String,
}

impl Draft {
    fn from_settings(settings: &Settings) -> Self {
        Self {
            settings: settings.clone(),
            bridge_text: settings.bridge_lines().join("\n"),
        }
    }

    fn candidate(&self) -> Settings {
        let mut settings = self.settings.clone();
        settings.bridges = bridges::split_bridge_text(&self.bridge_text);
        settings
    }
}

/// eframe application: owns the tray, the window state and the core handle.
pub struct TorTrayApp {
    core: Arc<Mutex<RealApp>>,
    paths: AppPaths,
    tray: Option<Tray>,
    show_flag: Arc<AtomicBool>,
    draft: Draft,
    adopted: Settings,
    dirty: bool,
    transport: FetchTransport,
    status_line: Option<String>,
    snapshot: Snapshot,
    log_tail: Vec<String>,
    last_log_read: Option<Instant>,
    exiting: bool,
}

impl TorTrayApp {
    /// Build the app from the shared core, the tray and the initial snapshot.
    pub fn new(
        core: Arc<Mutex<RealApp>>,
        paths: AppPaths,
        tray: Option<Tray>,
        show_flag: Arc<AtomicBool>,
        initial: Snapshot,
    ) -> Self {
        Self {
            core,
            paths,
            tray,
            show_flag,
            draft: Draft::from_settings(&initial.settings),
            adopted: initial.settings.clone(),
            dirty: false,
            transport: FetchTransport::Obfs4,
            status_line: None,
            snapshot: initial,
            log_tail: Vec::new(),
            last_log_read: None,
            exiting: false,
        }
    }

    fn lock_core(&self) -> MutexGuard<'_, RealApp> {
        match self.core.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn refresh_snapshot(&mut self) {
        let snapshot = self.lock_core().snapshot();
        self.snapshot = snapshot;
    }

    fn show_window(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn handle_action(&mut self, action: TrayAction, ctx: &egui::Context) {
        match action {
            TrayAction::ToggleRun => self.toggle_run(),
            TrayAction::ToggleBridges => self.toggle_bridges_from_tray(),
            TrayAction::OpenSettings => self.show_window(ctx),
            TrayAction::ToggleAutostart => {
                let enabled = !self.lock_core().snapshot().autostart;
                self.set_autostart(enabled);
            }
            TrayAction::Exit => {
                self.exit(ctx);
                return;
            }
        }
        self.refresh_snapshot();
    }

    fn toggle_run(&mut self) {
        {
            let mut core = self.lock_core();
            let snapshot = core.snapshot();
            if snapshot.running {
                core.stop();
            } else {
                core.start();
            }
        }
        self.refresh_snapshot();
    }

    fn toggle_bridges_from_tray(&mut self) {
        let enabled = !self.lock_core().settings().use_bridges;
        let result = self.lock_core().toggle_bridges(enabled);
        if let Err(err) = result {
            self.status_line = Some(err.to_string());
            return;
        }
        // Keep an unsaved draft in step with the tray toggle so it is not overwritten.
        self.draft.settings.use_bridges = enabled;
        self.adopted.use_bridges = enabled;
    }

    fn set_autostart(&mut self, enabled: bool) {
        self.lock_core().set_autostart(enabled);
    }

    fn save(&mut self) {
        let candidate = self.draft.candidate();
        let result = self.lock_core().save(candidate.clone());
        match result {
            Ok(()) => {
                self.dirty = false;
                self.adopted = candidate.clone();
                self.draft = Draft::from_settings(&candidate);
                self.status_line = Some("Settings saved.".to_string());
            }
            Err(err) => self.status_line = Some(err.to_string()),
        }
        self.refresh_snapshot();
    }

    fn revert(&mut self) {
        self.adopted = self.snapshot.settings.clone();
        self.draft = Draft::from_settings(&self.adopted);
        self.dirty = false;
        self.status_line = Some("Changes reverted.".to_string());
    }

    fn exit(&mut self, ctx: &egui::Context) {
        self.lock_core().quit();
        self.exiting = true;
        self.tray = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn adopt_snapshot_settings(&mut self) {
        if !self.dirty && self.snapshot.settings != self.adopted {
            self.adopted = self.snapshot.settings.clone();
            self.draft = Draft::from_settings(&self.adopted);
        }
    }

    fn poll_fetch_result(&mut self) {
        let Some(result) = self.lock_core().take_fetch_result() else {
            return;
        };
        match result {
            Ok(lines) => {
                let (text, added) = bridges::merge_into_text(&self.draft.bridge_text, &lines);
                if added > 0 {
                    self.draft.bridge_text = text;
                    self.dirty = true;
                    self.status_line =
                        Some(format!("Added {added} bridge line(s). Save to apply."));
                } else {
                    self.status_line = Some("No new bridges were added.".to_string());
                }
            }
            Err(err) => self.status_line = Some(err),
        }
    }

    fn refresh_log(&mut self) {
        let due = self
            .last_log_read
            .is_none_or(|at| at.elapsed() >= LOG_REFRESH);
        if due {
            self.log_tail = read_log_tail(&self.paths.log_file(), LOG_TAIL_LINES);
            self.last_log_read = Some(Instant::now());
        }
    }
}

impl eframe::App for TorTrayApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.show_flag.swap(false, Ordering::SeqCst) {
            self.show_window(ctx);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.exiting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if !self.exiting {
            if let Some(tray) = &self.tray
                && tray.poll_open_request()
            {
                self.show_window(ctx);
            }
            while let Some(action) = self.tray.as_ref().and_then(Tray::poll_action) {
                self.handle_action(action, ctx);
                if self.exiting {
                    break;
                }
            }
        }
        if self.exiting {
            return;
        }
        self.poll_fetch_result();
        self.refresh_snapshot();
        self.adopt_snapshot_settings();
        if let Some(tray) = self.tray.as_mut()
            && let Err(err) = tray.sync(&self.snapshot)
        {
            self.status_line = Some(format!("Could not update the tray icon: {err}"));
        }
        self.refresh_log();
        ctx.request_repaint_after(LOG_REFRESH);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| self.window_contents(ui));
        });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.tray = None;
        self.lock_core().quit();
    }
}

impl TorTrayApp {
    fn window_contents(&mut self, ui: &mut egui::Ui) {
        let before = self.draft.candidate();

        ui.horizontal(|ui| {
            ui.heading("TorTray");
            if let Some(version) = &self.snapshot.version {
                ui.weak(format!("tor {version}"));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Status:");
            ui.colored_label(
                state_color(&self.snapshot.state),
                self.snapshot.state.label(),
            );
        });
        ui.horizontal(|ui| {
            if self.snapshot.running {
                if ui.button("Stop Tor").clicked() {
                    self.toggle_run();
                }
            } else if ui.button("Start Tor").clicked() {
                self.toggle_run();
            }
            let mut autostart = self.snapshot.autostart;
            if ui.checkbox(&mut autostart, "Start with Windows").changed() {
                self.set_autostart(autostart);
            }
        });
        let message = self
            .status_line
            .clone()
            .or_else(|| self.snapshot.message.clone());
        if let Some(message) = message {
            ui.colored_label(egui::Color32::from_rgb(90, 150, 220), message);
        }

        ui.separator();
        ui.label("Connection");
        egui::Grid::new("connection_grid")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label("SOCKS port");
                ui.add(egui::DragValue::new(&mut self.draft.settings.socks_port).range(1..=65535));
                ui.end_row();

                ui.label("Control port");
                ui.add(
                    egui::DragValue::new(&mut self.draft.settings.control_port).range(1..=65535),
                );
                ui.end_row();

                ui.label("Data directory");
                let mut text = self.draft.settings.data_dir.to_string_lossy().into_owned();
                let changed = ui
                    .add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY))
                    .changed();
                if changed {
                    self.draft.settings.data_dir = PathBuf::from(text);
                }
                ui.end_row();

                ui.label("Log level");
                egui::ComboBox::from_id_salt("log_level")
                    .selected_text(self.draft.settings.log_level.to_string())
                    .show_ui(ui, |ui| {
                        for level in LogLevel::ALL {
                            ui.selectable_value(
                                &mut self.draft.settings.log_level,
                                level,
                                level.to_string(),
                            );
                        }
                    });
                ui.end_row();

                ui.label("Exit nodes");
                ui.add(
                    egui::TextEdit::singleline(&mut self.draft.settings.exit_nodes)
                        .desired_width(f32::INFINITY)
                        .hint_text("e.g. {us},{de} (empty: any exit)"),
                );
                ui.end_row();

                ui.label("");
                ui.checkbox(&mut self.draft.settings.strict_nodes, "Strict exit nodes");
                ui.end_row();
            });

        ui.separator();
        ui.label("Bridges");
        ui.checkbox(&mut self.draft.settings.use_bridges, "Use bridges");
        ui.add(
            egui::TextEdit::multiline(&mut self.draft.bridge_text)
                .font(egui::TextStyle::Monospace)
                .desired_rows(5)
                .desired_width(f32::INFINITY)
                .hint_text("obfs4 192.0.2.1:443 cert=... iat-mode=0"),
        );
        ui.horizontal(|ui| {
            let fetching = self.snapshot.fetching.is_some();
            ui.label("Fetch bridges from Tor Project:");
            ui.add_enabled_ui(!fetching, |ui| {
                egui::ComboBox::from_id_salt("fetch_transport")
                    .selected_text(self.transport.to_string())
                    .show_ui(ui, |ui| {
                        for transport in FetchTransport::ALL {
                            ui.selectable_value(&mut self.transport, transport, transport.key());
                        }
                    });
                if ui.button("Get bridges").clicked() {
                    {
                        let mut core = self.lock_core();
                        core.fetch_bridges(self.transport);
                    }
                    self.status_line = Some(format!("Fetching {} bridges…", self.transport.key()));
                    self.refresh_snapshot();
                }
            });
            if let Some(transport) = self.snapshot.fetching {
                ui.label(format!("Fetching {transport}…"));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Pluggable transport program");
            let mut text = self
                .draft
                .settings
                .lyrebird_path
                .to_string_lossy()
                .into_owned();
            let changed = ui
                .add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY))
                .changed();
            if changed {
                self.draft.settings.lyrebird_path = PathBuf::from(text);
            }
        });

        let after = self.draft.candidate();
        if after != before {
            self.dirty = true;
        }
        let errors = validation_errors(&after);
        for error in &errors {
            ui.colored_label(egui::Color32::from_rgb(220, 80, 80), error);
        }

        ui.separator();
        ui.horizontal(|ui| {
            let can_save = self.dirty && errors.is_empty();
            if ui
                .add_enabled(can_save, egui::Button::new("Save"))
                .clicked()
            {
                self.save();
            }
            if ui
                .add_enabled(self.dirty, egui::Button::new("Revert"))
                .clicked()
            {
                self.revert();
            }
            if self.dirty {
                ui.weak("Unsaved changes");
            }
        });

        ui.separator();
        ui.label("Log");
        egui::ScrollArea::vertical()
            .id_salt("log_tail")
            .max_height(150.0)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.log_tail.is_empty() {
                    ui.weak("No log lines yet.");
                } else {
                    for line in &self.log_tail {
                        ui.monospace(line);
                    }
                }
            });
    }
}

/// All validation messages for a candidate settings value.
fn validation_errors(settings: &Settings) -> Vec<String> {
    match settings.validate() {
        Ok(()) => Vec::new(),
        Err(SettingsError::Validation(errors)) => errors,
        Err(err) => vec![err.to_string()],
    }
}

fn state_color(state: &TorState) -> egui::Color32 {
    match state {
        TorState::Stopped => egui::Color32::from_rgb(150, 150, 150),
        TorState::Starting | TorState::Bootstrapping(_) => egui::Color32::from_rgb(230, 170, 30),
        TorState::Connected => egui::Color32::from_rgb(60, 180, 75),
        TorState::Failed(_) => egui::Color32::from_rgb(220, 70, 70),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_candidate_should_split_bridge_text_into_lines() {
        let dir = std::env::temp_dir().join("tortray-ui-draft");
        let settings = Settings::for_app_dir(&dir, PathBuf::from("C:/vendor"));
        let mut draft = Draft::from_settings(&settings);
        draft.bridge_text =
            "  obfs4 192.0.2.1:443 cert=abc \n\n snowflake 192.0.2.2:80  ".to_string();
        let candidate = draft.candidate();
        assert_eq!(
            candidate.bridges,
            vec![
                "obfs4 192.0.2.1:443 cert=abc".to_string(),
                "snowflake 192.0.2.2:80".to_string()
            ]
        );
    }

    #[test]
    fn draft_round_trip_should_keep_bridge_lines() {
        let dir = std::env::temp_dir().join("tortray-ui-roundtrip");
        let mut settings = Settings::for_app_dir(&dir, PathBuf::from("C:/vendor"));
        settings.bridges = vec!["obfs4 192.0.2.1:443 cert=abc".to_string()];
        let draft = Draft::from_settings(&settings);
        assert_eq!(draft.candidate(), settings);
    }
}

//! Windows system tray icon and menu.

use std::io;

use tortray::app::{Snapshot, TorState};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};

const STATUS_ID: &str = "status";
const TOGGLE_ID: &str = "toggle";
const BRIDGES_ID: &str = "bridges";
const SETTINGS_ID: &str = "settings";
const AUTOSTART_ID: &str = "autostart";
const EXIT_ID: &str = "exit";

const ICON_STOPPED: &[u8] = include_bytes!("../assets/icon-stopped.png");
const ICON_STARTING: &[u8] = include_bytes!("../assets/icon-starting.png");
const ICON_CONNECTED: &[u8] = include_bytes!("../assets/icon-connected.png");
const ICON_FAILED: &[u8] = include_bytes!("../assets/icon-failed.png");

/// Menu action selected by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// Start Tor when stopped, Stop Tor when running.
    ToggleRun,
    /// Flip the "Use Bridges" check item.
    ToggleBridges,
    /// Open the settings window.
    OpenSettings,
    /// Enable or disable "Start with Windows".
    ToggleAutostart,
    /// Stop tor and exit TorTray.
    Exit,
}

/// Which tray icon picture matches the tor state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconState {
    /// Grey icon.
    Stopped,
    /// Amber icon.
    Starting,
    /// Green icon.
    Connected,
    /// Red icon.
    Failed,
}

impl IconState {
    /// Map a tor state to its icon.
    pub fn from_state(state: &TorState) -> Self {
        match state {
            TorState::Stopped => Self::Stopped,
            TorState::Starting | TorState::Bootstrapping(_) => Self::Starting,
            TorState::Connected => Self::Connected,
            TorState::Failed(_) => Self::Failed,
        }
    }

    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Stopped => ICON_STOPPED,
            Self::Starting => ICON_STARTING,
            Self::Connected => ICON_CONNECTED,
            Self::Failed => ICON_FAILED,
        }
    }
}

/// Tray tooltip text: `TorTray — <status>`.
pub fn tooltip_text(state: &TorState) -> String {
    format!("TorTray — {}", state.label())
}

/// Toggle item text for the current run state.
pub fn toggle_text(running: bool) -> &'static str {
    if running { "Stop Tor" } else { "Start Tor" }
}

/// System tray icon with its menu.
pub struct Tray {
    _icon: TrayIcon,
    status: MenuItem,
    toggle: MenuItem,
    bridges: CheckMenuItem,
    settings: MenuItem,
    autostart: CheckMenuItem,
    exit: MenuItem,
    shown_icon: Option<IconState>,
    shown_tooltip: String,
    shown_running: Option<bool>,
    shown_bridges: Option<bool>,
    shown_autostart: Option<bool>,
}

impl Tray {
    /// Create the tray icon and menu in the order required by the spec.
    pub fn new() -> Result<Self, io::Error> {
        let status = MenuItem::with_id(STATUS_ID, "Stopped", false, None);
        let toggle = MenuItem::with_id(TOGGLE_ID, toggle_text(false), true, None);
        let bridges = CheckMenuItem::with_id(BRIDGES_ID, "Use Bridges", true, false, None);
        let settings = MenuItem::with_id(SETTINGS_ID, "Settings…", true, None);
        let autostart =
            CheckMenuItem::with_id(AUTOSTART_ID, "Start with Windows", true, false, None);
        let exit = MenuItem::with_id(EXIT_ID, "Exit", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &status,
            &toggle,
            &PredefinedMenuItem::separator(),
            &bridges,
            &settings,
            &autostart,
            &PredefinedMenuItem::separator(),
            &exit,
        ])
        .map_err(io::Error::other)?;

        let icon = decode_icon(ICON_STOPPED)?;
        let tray_icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip(tooltip_text(&TorState::Stopped))
            .with_icon(icon)
            .build()
            .map_err(io::Error::other)?;

        Ok(Self {
            _icon: tray_icon,
            status,
            toggle,
            bridges,
            settings,
            autostart,
            exit,
            shown_icon: Some(IconState::Stopped),
            shown_tooltip: tooltip_text(&TorState::Stopped),
            shown_running: Some(false),
            shown_bridges: Some(false),
            shown_autostart: Some(false),
        })
    }

    /// Apply a core snapshot to the menu text, checks, icon and tooltip.
    /// Only changed values are touched.
    pub fn sync(&mut self, snapshot: &Snapshot) -> Result<(), io::Error> {
        let status_text = snapshot.state.label();
        if self.status.text() != status_text {
            self.status.set_text(status_text);
        }
        if self.shown_running != Some(snapshot.running) {
            self.toggle.set_text(toggle_text(snapshot.running));
            self.shown_running = Some(snapshot.running);
        }
        if self.shown_bridges != Some(snapshot.settings.use_bridges) {
            self.bridges.set_checked(snapshot.settings.use_bridges);
            self.shown_bridges = Some(snapshot.settings.use_bridges);
        }
        if self.shown_autostart != Some(snapshot.autostart) {
            self.autostart.set_checked(snapshot.autostart);
            self.shown_autostart = Some(snapshot.autostart);
        }
        let icon_state = IconState::from_state(&snapshot.state);
        if self.shown_icon != Some(icon_state) {
            let icon = decode_icon(icon_state.bytes())?;
            self._icon.set_icon(Some(icon)).map_err(io::Error::other)?;
            self.shown_icon = Some(icon_state);
        }
        let tooltip = tooltip_text(&snapshot.state);
        if self.shown_tooltip != tooltip {
            self._icon
                .set_tooltip(Some(&tooltip))
                .map_err(io::Error::other)?;
            self.shown_tooltip = tooltip;
        }
        Ok(())
    }

    /// Return the next queued menu action, if any.
    pub fn poll_action(&self) -> Option<TrayAction> {
        let receiver = MenuEvent::receiver();
        while let Ok(event) = receiver.try_recv() {
            let action = if event.id == *self.toggle.id() {
                Some(TrayAction::ToggleRun)
            } else if event.id == *self.bridges.id() {
                Some(TrayAction::ToggleBridges)
            } else if event.id == *self.settings.id() {
                Some(TrayAction::OpenSettings)
            } else if event.id == *self.autostart.id() {
                Some(TrayAction::ToggleAutostart)
            } else if event.id == *self.exit.id() {
                Some(TrayAction::Exit)
            } else {
                None
            };
            if action.is_some() {
                return action;
            }
        }
        None
    }

    /// True when the user double-clicked the tray icon with the left button.
    pub fn poll_open_request(&self) -> bool {
        let receiver = TrayIconEvent::receiver();
        let mut open = false;
        while let Ok(event) = receiver.try_recv() {
            if matches!(
                event,
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            ) {
                open = true;
            }
        }
        open
    }
}

/// Decode a PNG asset to a tray icon.
fn decode_icon(bytes: &[u8]) -> Result<Icon, io::Error> {
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
    let mut reader = png::Decoder::new(io::Cursor::new(bytes))
        .read_info()
        .map_err(|err| invalid(err.to_string()))?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| invalid("icon buffer is too large".to_string()))?;
    let mut buffer = vec![0_u8; size];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|err| invalid(err.to_string()))?;
    let pixels = &buffer[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(pixels.len() / 3 * 4);
            for chunk in pixels.as_chunks::<3>().0 {
                out.extend_from_slice(chunk);
                out.push(u8::MAX);
            }
            out
        }
        other => {
            return Err(invalid(format!("unsupported icon color type {other:?}")));
        }
    };
    Icon::from_rgba(rgba, info.width, info.height).map_err(|err| invalid(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_state_should_map_starting_and_bootstrapping_to_starting() {
        assert_eq!(
            IconState::from_state(&TorState::Starting),
            IconState::Starting
        );
        assert_eq!(
            IconState::from_state(&TorState::Bootstrapping(40)),
            IconState::Starting
        );
    }

    #[test]
    fn icon_state_should_map_connected_stopped_and_failed() {
        assert_eq!(
            IconState::from_state(&TorState::Connected),
            IconState::Connected
        );
        assert_eq!(
            IconState::from_state(&TorState::Stopped),
            IconState::Stopped
        );
        assert_eq!(
            IconState::from_state(&TorState::Failed("x".to_string())),
            IconState::Failed
        );
    }

    #[test]
    fn tooltip_should_have_required_prefix_and_status() {
        assert_eq!(tooltip_text(&TorState::Stopped), "TorTray — Stopped");
        assert_eq!(
            tooltip_text(&TorState::Bootstrapping(25)),
            "TorTray — Bootstrapping 25%"
        );
    }

    #[test]
    fn toggle_text_should_follow_running_state() {
        assert_eq!(toggle_text(true), "Stop Tor");
        assert_eq!(toggle_text(false), "Start Tor");
    }

    #[test]
    fn embedded_icons_should_decode_to_rgba() {
        for state in [
            IconState::Stopped,
            IconState::Starting,
            IconState::Connected,
            IconState::Failed,
        ] {
            let icon = decode_icon(state.bytes());
            assert!(icon.is_ok(), "icon {state:?} should decode");
        }
    }
}

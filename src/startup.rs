//! "Start with Windows" wrapper over the HKCU `Run` key.

use std::path::PathBuf;

use auto_launch::{AutoLaunch, AutoLaunchBuilder};

const APP_NAME: &str = "TorTray";
const LOGIN_ARG: &str = "--minimized";

/// Errors from the login-startup setting.
#[derive(Debug, thiserror::Error)]
pub enum AutostartError {
    /// The executable path could not be determined.
    #[error("could not find the TorTray executable: {0}")]
    CurrentExe(std::io::Error),
    /// The auto-launch API failed.
    #[error("could not change Start with Windows: {0}")]
    AutoLaunch(#[from] auto_launch::Error),
}

/// Reads and changes the "Start with Windows" state.
pub trait Autostart: Send {
    /// True when TorTray is registered to start at login.
    fn is_enabled(&self) -> Result<bool, AutostartError>;
    /// Enable or disable login startup.
    fn set_enabled(&self, enabled: bool) -> Result<(), AutostartError>;
}

/// Windows implementation that registers the current executable with `--minimized`.
pub struct WindowsAutostart {
    exe: PathBuf,
}

impl WindowsAutostart {
    /// Build the autostart helper for the current executable.
    pub fn new() -> Result<Self, AutostartError> {
        let exe = std::env::current_exe().map_err(AutostartError::CurrentExe)?;
        Ok(Self { exe })
    }

    fn entry(&self) -> Result<AutoLaunch, AutostartError> {
        let exe = self.exe.to_string_lossy().into_owned();
        let launch = AutoLaunchBuilder::new()
            .set_app_name(APP_NAME)
            .set_app_path(&exe)
            .set_args(&[LOGIN_ARG])
            .build()?;
        Ok(launch)
    }
}

impl Autostart for WindowsAutostart {
    fn is_enabled(&self) -> Result<bool, AutostartError> {
        Ok(self.entry()?.is_enabled()?)
    }

    fn set_enabled(&self, enabled: bool) -> Result<(), AutostartError> {
        let entry = self.entry()?;
        if enabled {
            entry.enable()?;
        } else {
            entry.disable()?;
        }
        Ok(())
    }
}

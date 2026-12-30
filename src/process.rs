//! Spawning and killing the bundled `tor.exe`.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// Description of the process to launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    /// Executable path.
    pub program: PathBuf,
    /// Command-line arguments.
    pub args: Vec<String>,
    /// Working directory.
    pub cwd: PathBuf,
    /// File that receives stdout and stderr.
    pub stdout_log: PathBuf,
}

/// A running child process.
pub trait ProcessHandle: Send {
    /// True while the process has not exited.
    fn is_running(&mut self) -> bool;
    /// Kill the process and wait for it to exit.
    fn kill(&mut self);
}

/// Launches child processes (real spawn in production, fake in tests).
pub trait ProcessLauncher: Send {
    /// Handle type for launched processes.
    type Handle: ProcessHandle;
    /// Start the process described by `spec`.
    fn launch(&mut self, spec: &LaunchSpec) -> Result<Self::Handle, ProcessError>;
}

/// Errors from launching tor.
#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    /// The executable does not exist.
    #[error("tor.exe was not found at {0}")]
    MissingProgram(PathBuf),
    /// The process could not be started.
    #[error("could not start tor: {0}")]
    Spawn(#[from] io::Error),
}

/// Real launcher that spawns a child process with redirected output.
pub struct RealLauncher;

impl ProcessLauncher for RealLauncher {
    type Handle = ChildHandle;

    fn launch(&mut self, spec: &LaunchSpec) -> Result<ChildHandle, ProcessError> {
        if !spec.program.is_file() {
            return Err(ProcessError::MissingProgram(spec.program.clone()));
        }
        if let Some(parent) = spec.stdout_log.parent() {
            fs::create_dir_all(parent)?;
        }
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&spec.stdout_log)?;
        let stderr = log.try_clone()?;
        let child = Command::new(&spec.program)
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(stderr))
            .spawn()?;
        Ok(ChildHandle { child })
    }
}

/// Handle to a real child process.
pub struct ChildHandle {
    child: Child,
}

impl ProcessHandle for ChildHandle {
    fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

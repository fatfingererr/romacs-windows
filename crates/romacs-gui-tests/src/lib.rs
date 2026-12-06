//! GUI visual test harness for Romacs.
//!
//! The crate keeps GUI checks text-first for automation: each scenario has an
//! explicit display backend and writes stable JSON/PNG/log artifacts under
//! `target/romacs-gui-tests`.

use std::fs;
pub mod interaction;
use std::io;
use std::io::Read;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiBackend {
    LinuxX11,
    LinuxWayland,
    Macos,
    Windows,
}

impl GuiBackend {
    pub fn runner_kind(self) -> RunnerKind {
        match self {
            Self::LinuxX11 => RunnerKind::Xvfb,
            Self::LinuxWayland => RunnerKind::WestonHeadless,
            Self::Macos | Self::Windows => RunnerKind::CurrentDesktopSession,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::LinuxX11 => "linux-x11",
            Self::LinuxWayland => "linux-wayland",
            Self::Macos => "macos",
            Self::Windows => "windows",
        }
    }

    fn winit_unix_backend(self) -> Option<&'static str> {
        match self {
            Self::LinuxX11 => Some("x11"),
            Self::LinuxWayland => Some("wayland"),
            Self::Macos | Self::Windows => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunnerKind {
    Xvfb,
    WestonHeadless,
    CurrentDesktopSession,
}

impl RunnerKind {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Xvfb => "xvfb",
            Self::WestonHeadless => "weston-headless",
            Self::CurrentDesktopSession => "current-desktop-session",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplayHarness {
    Xvfb,
    WestonHeadless(WaylandOutput),
    CurrentDesktopSession,
}

pub use romacs_infra::display::{WaylandOutput, WestonDesktop, start_weston_with_desktop};
use romacs_infra::display::{start_weston_headless, start_xvfb};

impl DisplayHarness {
    pub fn for_backend(backend: GuiBackend) -> Self {
        match backend {
            GuiBackend::LinuxX11 => Self::Xvfb,
            GuiBackend::LinuxWayland => Self::WestonHeadless(WaylandOutput::Standard),
            GuiBackend::Macos | GuiBackend::Windows => Self::CurrentDesktopSession,
        }
    }

    pub fn required_env(&self) -> &'static [&'static str] {
        match self {
            Self::Xvfb => &["DISPLAY"],
            Self::WestonHeadless(_) => &["XDG_RUNTIME_DIR", "WAYLAND_DISPLAY"],
            Self::CurrentDesktopSession => &[],
        }
    }

    pub fn start_session(&self, artifact_root: impl AsRef<Path>) -> io::Result<DisplaySession> {
        match self {
            Self::WestonHeadless(output) => start_weston_headless(artifact_root.as_ref(), *output),
            Self::Xvfb => start_xvfb(artifact_root.as_ref()),
            Self::CurrentDesktopSession => Ok(DisplaySession::current_desktop()),
        }
    }
}

pub use romacs_infra::display::DisplaySession;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiArtifactSet {
    pub json: PathBuf,
    pub png: PathBuf,
    pub stderr: PathBuf,
    pub stdout: PathBuf,
    pub gui_state: PathBuf,
    /// Raw `prin1` result of the font-selection oracle form in GNU Emacs.
    pub gnu_font_result: PathBuf,
    /// Raw `prin1` result of the same font-selection oracle form in Romacs.
    pub romacs_font_result: PathBuf,
    /// Text diff between `gnu_font_result` and `romacs_font_result`.
    pub font_oracle_diff: PathBuf,
    /// Romacs diagnostic log for the scenario.
    pub romacs_log: PathBuf,
}

impl GuiArtifactSet {
    pub fn new(root: impl Into<PathBuf>, backend: GuiBackend, scenario_name: &str) -> Self {
        let dir = root.into().join(backend.slug());
        Self {
            json: dir.join(format!("{scenario_name}.json")),
            png: dir.join(format!("{scenario_name}.png")),
            stderr: dir.join(format!("{scenario_name}.stderr.log")),
            stdout: dir.join(format!("{scenario_name}.stdout.log")),
            gui_state: dir.join(format!("{scenario_name}.gui-state.json")),
            gnu_font_result: dir.join(format!("{scenario_name}.gnu-result.el")),
            romacs_font_result: dir.join(format!("{scenario_name}.romacs-result.el")),
            font_oracle_diff: dir.join(format!("{scenario_name}.font-oracle.diff")),
            romacs_log: dir.join(format!("{scenario_name}.romacs.log")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiScenario {
    pub name: String,
    pub script: PathBuf,
}

impl GuiScenario {
    pub fn new(name: impl Into<String>, script: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            script: script.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiTestPlan {
    backend: GuiBackend,
    artifact_root: PathBuf,
    scenario: GuiScenario,
    program: Option<PathBuf>,
    args: Option<Vec<String>>,
    extra_env: Vec<(String, String)>,
}

impl GuiTestPlan {
    pub fn new(
        backend: GuiBackend,
        _workspace_root: impl Into<PathBuf>,
        artifact_root: impl Into<PathBuf>,
        scenario: GuiScenario,
    ) -> Self {
        Self {
            backend,
            artifact_root: artifact_root.into(),
            scenario,
            program: None,
            args: None,
            extra_env: Vec::new(),
        }
    }

    pub fn with_program(mut self, program: impl Into<PathBuf>) -> Self {
        self.program = Some(program.into());
        self
    }

    /// Replace the default `-Q -l SCENARIO` argv for startup-lifecycle tests
    /// whose public seam is an init directory or another command-line mode.
    pub fn with_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args = Some(args.into_iter().map(Into::into).collect());
        self
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_env.push((key.into(), value.into()));
        self
    }

    pub fn command_spec(&self) -> CommandSpec {
        let artifacts = GuiArtifactSet::new(
            &self.artifact_root,
            self.backend,
            self.scenario.name.as_str(),
        );
        let mut command = CommandSpec {
            program: self
                .program
                .clone()
                .unwrap_or_else(|| PathBuf::from("emacs")),
            args: self.args.clone().unwrap_or_else(|| {
                vec![
                    "-Q".to_string(),
                    "-l".to_string(),
                    path_to_string(&self.scenario.script),
                ]
            }),
            env: vec![
                (
                    "ROMACS_DEBUG_FIRST_FRAME_READBACK".to_string(),
                    "1".to_string(),
                ),
                ("ROMACS_DEBUG_SURFACE_READBACK".to_string(), "1".to_string()),
                (
                    "ROMACS_DEBUG_SURFACE_READBACK_PNG".to_string(),
                    path_to_string(&artifacts.png),
                ),
                (
                    "ROMACS_GUI_STATE_JSON".to_string(),
                    path_to_string(&artifacts.gui_state),
                ),
                (
                    "ROMACS_GUI_FONT_SELECTION_RESULT".to_string(),
                    path_to_string(&artifacts.romacs_font_result),
                ),
            ],
        };

        if let Some(winit_backend) = self.backend.winit_unix_backend() {
            command
                .env
                .push(("WINIT_UNIX_BACKEND".to_string(), winit_backend.to_string()));
        }
        command.env.extend(self.extra_env.iter().cloned());

        command
    }

    pub fn write_manifest(&self) -> io::Result<GuiArtifactSet> {
        let artifacts = GuiArtifactSet::new(
            &self.artifact_root,
            self.backend,
            self.scenario.name.as_str(),
        );
        let command = self.command_spec();
        self.write_manifest_json(&artifacts, planned_manifest(self, &command, &artifacts))?;
        Ok(artifacts)
    }

    pub fn run_with(
        &self,
        runner: &mut impl GuiCommandRunner,
        options: GuiRunOptions,
    ) -> io::Result<GuiRunResult> {
        let artifacts = self.write_manifest()?;
        let command = self.command_spec();
        let output = runner.run(&command, &artifacts, &options)?;

        if let Some(parent) = artifacts.stderr.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&artifacts.stderr, &output.stderr)?;
        fs::write(&artifacts.stdout, &output.stdout)?;

        let png_bytes = fs::metadata(&artifacts.png)
            .ok()
            .map(|metadata| metadata.len())
            .filter(|len| *len > 0);
        let status = if png_bytes.is_some() && (output.exit_code == Some(0) || output.timed_out) {
            GuiRunStatus::Passed
        } else if output.timed_out {
            GuiRunStatus::TimedOut
        } else {
            GuiRunStatus::Failed
        };
        let stderr_bytes = output.stderr.len() as u64;
        let stdout_bytes = output.stdout.len() as u64;
        let gui_state = read_gui_state(&artifacts.gui_state)?;
        let gui_state_bytes = fs::metadata(&artifacts.gui_state)
            .ok()
            .map(|metadata| metadata.len())
            .filter(|len| *len > 0);
        let romacs_font_result_bytes = fs::metadata(&artifacts.romacs_font_result)
            .ok()
            .map(|metadata| metadata.len())
            .filter(|len| *len > 0);
        let romacs_log_bytes = fs::metadata(&artifacts.romacs_log)
            .ok()
            .map(|metadata| metadata.len())
            .filter(|len| *len > 0);
        let readback_diagnostics = readback_diagnostics(&output.stderr);
        let failure_reason = failure_reason(status, output.exit_code, png_bytes);
        let result = GuiRunResult {
            artifacts: artifacts.clone(),
            status,
            exit_code: output.exit_code,
            timed_out: output.timed_out,
            png_bytes,
            gui_state_bytes,
            romacs_font_result_bytes,
            romacs_log_bytes,
            stderr_bytes,
            stdout_bytes,
            gui_state,
            readback_diagnostics,
            failure_reason,
        };

        self.write_manifest_json(&artifacts, result_manifest(self, &command, &result))?;
        Ok(result)
    }

    fn write_manifest_json(
        &self,
        artifacts: &GuiArtifactSet,
        manifest: serde_json::Value,
    ) -> io::Result<()> {
        if let Some(parent) = artifacts.json.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&artifacts.json, format!("{}\n", manifest))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl CommandSpec {
    pub fn env_value(&self, key: &str) -> Option<&str> {
        self.env
            .iter()
            .find_map(|(candidate, value)| (candidate == key).then_some(value.as_str()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuiRunOptions {
    pub timeout: Duration,
}

impl GuiRunOptions {
    pub fn with_timeout(timeout: Duration) -> Self {
        Self { timeout }
    }
}

impl Default for GuiRunOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiRunStatus {
    Passed,
    Failed,
    TimedOut,
}

impl GuiRunStatus {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::TimedOut => "timed-out",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiCommandOutput {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
}

pub trait GuiCommandRunner {
    fn run(
        &mut self,
        command: &CommandSpec,
        artifacts: &GuiArtifactSet,
        options: &GuiRunOptions,
    ) -> io::Result<GuiCommandOutput>;
}

#[derive(Debug, Default)]
pub struct ProcessGuiCommandRunner;

impl GuiCommandRunner for ProcessGuiCommandRunner {
    fn run(
        &mut self,
        command: &CommandSpec,
        _artifacts: &GuiArtifactSet,
        options: &GuiRunOptions,
    ) -> io::Result<GuiCommandOutput> {
        let mut child = Command::new(&command.program)
            .args(&command.args)
            .envs(command.env.iter().map(|(key, value)| (key, value)))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        let stdout = child.stdout.take().expect("stdout pipe should be captured");
        let stderr = child.stderr.take().expect("stderr pipe should be captured");
        let stdout_reader = thread::spawn(move || read_pipe(stdout));
        let stderr_reader = thread::spawn(move || read_pipe(stderr));

        let start = Instant::now();
        let (exit_code, timed_out) = loop {
            if let Some(status) = child.try_wait()? {
                break (status.code(), false);
            }
            if start.elapsed() >= options.timeout {
                let _ = child.kill();
                let status = child.wait()?;
                break (status.code(), true);
            }
            thread::sleep(Duration::from_millis(50));
        };

        let stdout = stdout_reader.join().unwrap_or_else(|_| Ok(String::new()))?;
        let stderr = stderr_reader.join().unwrap_or_else(|_| Ok(String::new()))?;

        Ok(GuiCommandOutput {
            exit_code,
            timed_out,
            stdout,
            stderr,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiRunResult {
    pub artifacts: GuiArtifactSet,
    pub status: GuiRunStatus,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub png_bytes: Option<u64>,
    pub gui_state_bytes: Option<u64>,
    pub romacs_font_result_bytes: Option<u64>,
    pub romacs_log_bytes: Option<u64>,
    pub stderr_bytes: u64,
    pub stdout_bytes: u64,
    pub gui_state: Option<serde_json::Value>,
    pub readback_diagnostics: Vec<String>,
    pub failure_reason: Option<String>,
}

fn read_pipe(mut pipe: impl Read) -> io::Result<String> {
    let mut output = String::new();
    pipe.read_to_string(&mut output)?;
    Ok(output)
}

fn planned_manifest(
    plan: &GuiTestPlan,
    command: &CommandSpec,
    artifacts: &GuiArtifactSet,
) -> serde_json::Value {
    serde_json::json!({
        "status": "planned",
        "scenario": plan.scenario.name,
        "backend": plan.backend.slug(),
        "runner": plan.backend.runner_kind().slug(),
        "command": command_json(command),
        "expected_artifacts": artifacts_json(artifacts),
        "ai_agent_note": "Read this JSON and the stderr log first. Open the PNG only when visual inspection is needed.",
    })
}

fn result_manifest(
    plan: &GuiTestPlan,
    command: &CommandSpec,
    result: &GuiRunResult,
) -> serde_json::Value {
    serde_json::json!({
        "status": result.status.slug(),
        "scenario": plan.scenario.name,
        "backend": plan.backend.slug(),
        "runner": plan.backend.runner_kind().slug(),
        "command": command_json(command),
        "expected_artifacts": artifacts_json(&result.artifacts),
        "observed_artifacts": {
            "png_exists": result.png_bytes.is_some(),
            "png_bytes": result.png_bytes,
            "gui_state_exists": result.gui_state_bytes.is_some(),
            "gui_state_bytes": result.gui_state_bytes,
            "romacs_font_result_exists": result.romacs_font_result_bytes.is_some(),
            "romacs_font_result_bytes": result.romacs_font_result_bytes,
            "romacs_log_exists": result.romacs_log_bytes.is_some(),
            "romacs_log_bytes": result.romacs_log_bytes,
            "stderr_bytes": result.stderr_bytes,
            "stdout_bytes": result.stdout_bytes,
        },
        "gui_state": result.gui_state,
        "process": {
            "exit_code": result.exit_code,
            "timed_out": result.timed_out,
        },
        "readback_diagnostics": result.readback_diagnostics,
        "failure_reason": result.failure_reason,
        "ai_agent_note": "Use status, observed_artifacts, stderr, and readback_diagnostics for automated checks. The PNG is supplemental visual evidence.",
    })
}

fn command_json(command: &CommandSpec) -> serde_json::Value {
    serde_json::json!({
        "program": path_to_string(&command.program),
        "args": command.args,
        "env": command.env.iter().cloned().collect::<std::collections::BTreeMap<_, _>>(),
    })
}

fn artifacts_json(artifacts: &GuiArtifactSet) -> serde_json::Value {
    serde_json::json!({
        "json": path_to_string(&artifacts.json),
        "png": path_to_string(&artifacts.png),
        "stderr": path_to_string(&artifacts.stderr),
        "stdout": path_to_string(&artifacts.stdout),
        "gui_state": path_to_string(&artifacts.gui_state),
        "gnu_font_result": path_to_string(&artifacts.gnu_font_result),
        "romacs_font_result": path_to_string(&artifacts.romacs_font_result),
        "font_oracle_diff": path_to_string(&artifacts.font_oracle_diff),
        "romacs_log": path_to_string(&artifacts.romacs_log),
    })
}

fn read_gui_state(path: &Path) -> io::Result<Option<serde_json::Value>> {
    match fs::read_to_string(path) {
        Ok(contents) => serde_json::from_str(&contents)
            .map(Some)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn readback_diagnostics(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("surface readback") || lower.contains("bottom_band_avg")
        })
        .map(str::to_string)
        .collect()
}

fn failure_reason(
    status: GuiRunStatus,
    exit_code: Option<i32>,
    png_bytes: Option<u64>,
) -> Option<String> {
    match (status, exit_code, png_bytes) {
        (GuiRunStatus::Passed, _, _) => None,
        (GuiRunStatus::TimedOut, _, _) => Some("GUI command timed out".to_string()),
        (GuiRunStatus::Failed, Some(0), None) => Some("PNG artifact was not generated".to_string()),
        (GuiRunStatus::Failed, Some(code), _) => {
            Some(format!("GUI command exited with status {code}"))
        }
        (GuiRunStatus::Failed, None, _) => Some("GUI command exited without a status".to_string()),
    }
}

fn path_to_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

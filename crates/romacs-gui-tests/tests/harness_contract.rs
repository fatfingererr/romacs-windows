use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use romacs_gui_tests::{
    DisplayHarness, GuiArtifactSet, GuiBackend, GuiCommandOutput, GuiCommandRunner, GuiRunOptions,
    GuiRunStatus, GuiScenario, GuiTestPlan, RunnerKind,
};

#[test]
fn all_supported_backends_have_explicit_runner_kind() {
    let cases = [
        (GuiBackend::LinuxX11, RunnerKind::Xvfb),
        (GuiBackend::LinuxWayland, RunnerKind::WestonHeadless),
        (GuiBackend::Macos, RunnerKind::CurrentDesktopSession),
        (GuiBackend::Windows, RunnerKind::CurrentDesktopSession),
    ];

    for (backend, runner) in cases {
        assert_eq!(backend.runner_kind(), runner);
    }
}

#[test]
fn artifact_paths_are_backend_and_scenario_qualified() {
    let artifacts = GuiArtifactSet::new(
        PathBuf::from("target/romacs-gui-tests"),
        GuiBackend::LinuxWayland,
        "startup-smoke",
    );

    assert_eq!(
        artifacts.json,
        PathBuf::from("target/romacs-gui-tests/linux-wayland/startup-smoke.json")
    );
    assert_eq!(
        artifacts.png,
        PathBuf::from("target/romacs-gui-tests/linux-wayland/startup-smoke.png")
    );
    assert_eq!(
        artifacts.stderr,
        PathBuf::from("target/romacs-gui-tests/linux-wayland/startup-smoke.stderr.log")
    );
    assert_eq!(
        artifacts.stdout,
        PathBuf::from("target/romacs-gui-tests/linux-wayland/startup-smoke.stdout.log")
    );
    assert_eq!(
        artifacts.gui_state,
        PathBuf::from("target/romacs-gui-tests/linux-wayland/startup-smoke.gui-state.json")
    );
}

#[test]
fn artifact_paths_include_font_oracle_artifacts() {
    let artifacts = GuiArtifactSet::new(
        PathBuf::from("target/romacs-gui-tests"),
        GuiBackend::LinuxX11,
        "font-selection-noto-bold",
    );

    assert_eq!(
        artifacts.gnu_font_result,
        PathBuf::from("target/romacs-gui-tests/linux-x11/font-selection-noto-bold.gnu-result.el")
    );
    assert_eq!(
        artifacts.romacs_font_result,
        PathBuf::from(
            "target/romacs-gui-tests/linux-x11/font-selection-noto-bold.romacs-result.el"
        )
    );
    assert_eq!(
        artifacts.font_oracle_diff,
        PathBuf::from(
            "target/romacs-gui-tests/linux-x11/font-selection-noto-bold.font-oracle.diff"
        )
    );
    assert_eq!(
        artifacts.romacs_log,
        PathBuf::from("target/romacs-gui-tests/linux-x11/font-selection-noto-bold.romacs.log")
    );
}

#[test]
fn font_selection_fixture_uses_matrix_cases_with_labels_and_probe_text() {
    let fixture =
        workspace_root().join("crates/romacs-gui-tests/fixtures/font-selection-noto-bold.el");
    let contents = std::fs::read_to_string(&fixture).expect("font selection fixture should exist");

    assert!(contents.contains("romacs-font-selection-cases"));
    assert!(contents.contains("romacs-font-selection-weight-candidates"));
    assert!(contents.contains("romacs-font-selection-slant-candidates"));
    assert!(contents.contains("romacs-font-selection-size-candidates"));
    assert!(contents.contains("romacs-font-selection-label"));
    for weight in [
        "thin",
        "ultra-light",
        "light",
        "semi-light",
        "regular",
        "medium",
        "semi-bold",
        "bold",
        "extra-bold",
        "black",
        "ultra-heavy",
    ] {
        assert!(
            contents.contains(&format!(":weight {weight}")),
            "fixture should probe GNU semantic weight candidate {weight}"
        );
    }
    for slant in [
        "reverse-oblique",
        "reverse-italic",
        "normal",
        "italic",
        "oblique",
    ] {
        assert!(
            contents.contains(&format!(":slant {slant}")),
            "fixture should probe GNU semantic slant candidate {slant}"
        );
    }
    assert!(contents.contains("\"noto-sans-weight-%s-h150-s12\""));
    assert!(contents.contains("\"noto-sans-slant-%s-h150-s12\""));
    assert!(contents.contains("\"noto-sans-size-bold-normal-h%s-s%s\""));
    assert!(contents.contains("\"Noto Sans\""));
    assert!(contents.contains(":height 220"));
    assert!(contents.contains(":size 18"));
    assert!(contents.contains("romacs-font-selection-text \"romacs\""));
    assert!(contents.contains(":text romacs-font-selection-text"));
    assert!(contents.contains(":label"));
    assert!(contents.contains("font-at"));
    assert!(contents.contains("font-info"));
    assert!(contents.contains("ROMACS_GUI_FONT_SELECTION_RESULT"));
    assert!(
        !contents.contains(":weight semibold"),
        "fixture should skip weight aliases"
    );
    assert!(
        !contents.contains(":weight heavy"),
        "fixture should skip weight aliases"
    );
}

#[test]
fn linux_x11_plan_sets_backend_and_readback_environment() {
    let scenario = GuiScenario::new("startup-smoke", "crates/romacs-gui-tests/tests/fixtures/romacs-face-test.el");
    let plan = GuiTestPlan::new(
        GuiBackend::LinuxX11,
        PathBuf::from("/repo"),
        PathBuf::from("/repo/target/romacs-gui-tests"),
        scenario,
    );
    let command = plan.command_spec();

    assert_eq!(command.program, PathBuf::from("emacs"));
    assert!(command.args.contains(&"-Q".into()));
    assert!(command.args.contains(&"-l".into()));
    assert!(
        command
            .args
            .contains(&"crates/romacs-gui-tests/tests/fixtures/romacs-face-test.el".into())
    );
    assert_eq!(command.env_value("WINIT_UNIX_BACKEND"), Some("x11"));
    assert_eq!(
        command.env_value("ROMACS_DEBUG_FIRST_FRAME_READBACK"),
        Some("1")
    );
    assert_eq!(
        command.env_value("ROMACS_DEBUG_SURFACE_READBACK"),
        Some("1")
    );
    assert_eq!(
        command.env_value("ROMACS_DEBUG_SURFACE_READBACK_PNG"),
        Some("/repo/target/romacs-gui-tests/linux-x11/startup-smoke.png")
    );
    assert_eq!(
        command.env_value("ROMACS_GUI_FONT_SELECTION_RESULT"),
        Some("/repo/target/romacs-gui-tests/linux-x11/startup-smoke.romacs-result.el")
    );
}

#[test]
fn display_harness_reports_missing_linux_display_inputs() {
    let x11 = DisplayHarness::for_backend(GuiBackend::LinuxX11);
    let wayland = DisplayHarness::for_backend(GuiBackend::LinuxWayland);

    assert_eq!(x11.required_env(), &["DISPLAY"]);
    assert_eq!(
        wayland.required_env(),
        &["XDG_RUNTIME_DIR", "WAYLAND_DISPLAY"]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn wayland_session_owns_runtime_below_long_artifact_root() {
    let root = romacs_infra::workspace_root()
        .join("target/romacs-gui-tests")
        .join(format!(
            "long-wayland-{}-{}",
            std::process::id(),
            "x".repeat(100)
        ));
    let session = DisplayHarness::for_backend(GuiBackend::LinuxWayland)
        .start_session(&root)
        .expect("owned Wayland session tolerates a long checkout path");
    let get = |key: &str| {
        session
            .env()
            .iter()
            .find(|(name, _)| name == key)
            .unwrap()
            .1
            .clone()
    };
    let runtime = PathBuf::from(get("XDG_RUNTIME_DIR"));
    let owned_runtime = runtime.canonicalize().unwrap();
    assert!(owned_runtime.starts_with(root.canonicalize().unwrap()));
    assert!(runtime.join(get("WAYLAND_DISPLAY")).exists());
    drop(session);
    assert!(
        !owned_runtime.exists(),
        "session must remove its owned runtime directory"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn x11_session_owns_authenticated_tcp_display_below_artifact_root() {
    let workspace = romacs_infra::workspace_root();
    let root = workspace.join(format!(
        "target/romacs-gui-tests/xvfb-contract-{}",
        std::process::id()
    ));
    assert!(
        !root.exists(),
        "refusing pre-existing owned test root {root:?}"
    );

    let session = DisplayHarness::for_backend(GuiBackend::LinuxX11)
        .start_session(&root)
        .expect("start authenticated TCP-only Xvfb");
    let display = session
        .env()
        .iter()
        .find_map(|(name, value)| (name == "DISPLAY").then_some(value.clone()))
        .expect("session publishes DISPLAY");
    let authority = session
        .env()
        .iter()
        .find_map(|(name, value)| (name == "XAUTHORITY").then_some(PathBuf::from(value)))
        .expect("session publishes XAUTHORITY");
    assert!(display.starts_with("127.0.0.1:"), "DISPLAY was {display}");
    assert!(authority.starts_with(&root));
    assert!(authority.is_file());
    for name in ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"] {
        assert_eq!(
            session
                .env()
                .iter()
                .find_map(|(key, value)| (key == name).then_some(value.as_str())),
            Some(""),
            "Xvfb clients must not inherit the user's Wayland connection"
        );
    }
    assert_eq!(
        session
            .env()
            .iter()
            .find_map(|(key, value)| (key == "GDK_BACKEND").then_some(value.as_str())),
        Some("x11"),
        "GTK clients must use the owned X11 display"
    );
    let owned_session_root = authority
        .parent()
        .expect("Xauthority is below an owned session root")
        .to_path_buf();

    let authenticated = romacs_infra::display::display_tool("xdpyinfo")
        .env("DISPLAY", &display)
        .env("XAUTHORITY", &authority)
        .output()
        .expect("launch authenticated X11 client");
    assert!(
        authenticated.status.success(),
        "authenticated X11 client failed: {}",
        String::from_utf8_lossy(&authenticated.stderr)
    );

    let unauthorized_authority = owned_session_root.join("unauthorized-Xauthority");
    std::fs::write(&unauthorized_authority, []).expect("create empty unauthorized authority");
    let unauthorized = romacs_infra::display::display_tool("xdpyinfo")
        .env("DISPLAY", &display)
        .env("XAUTHORITY", &unauthorized_authority)
        .output()
        .expect("launch unauthorized X11 client");
    assert!(
        !unauthorized.status.success(),
        "X11 server accepted a client without its generated cookie"
    );

    // The session, not the count of connected probe clients, owns server
    // lifetime. A reset between xdotool polls can race the editor's connection.
    let set_property = Command::new("xprop")
        .args([
            "-root",
            "-f",
            "ROMACS_GUI_SESSION",
            "8s",
            "-set",
            "ROMACS_GUI_SESSION",
            "alive",
        ])
        .env("DISPLAY", &display)
        .env("XAUTHORITY", &authority)
        .output()
        .expect("set owned X11 session marker");
    assert!(set_property.status.success(), "{set_property:?}");
    let read_property = Command::new("xprop")
        .args(["-root", "ROMACS_GUI_SESSION"])
        .env("DISPLAY", &display)
        .env("XAUTHORITY", &authority)
        .output()
        .expect("read marker after the previous client disconnected");
    assert!(
        read_property.status.success()
            && String::from_utf8_lossy(&read_property.stdout).contains("alive"),
        "X11 session reset between clients: {read_property:?}"
    );

    // A second session starts with the same display-number candidate. It
    // must not accept the first server's TCP listener as its own readiness.
    let second_root = root.join("second-session");
    let second = DisplayHarness::for_backend(GuiBackend::LinuxX11)
        .start_session(&second_root)
        .expect("start an independently authenticated second X11 session");
    let second_display = second
        .env()
        .iter()
        .find_map(|(name, value)| (name == "DISPLAY").then_some(value))
        .unwrap();
    assert_ne!(second_display, &display, "sessions must not share a server");
    let second_client = romacs_infra::display::display_tool("xdpyinfo")
        .envs(second.env().iter().map(|(name, value)| (name, value)))
        .output()
        .expect("connect using the second session's own credentials");
    assert!(second_client.status.success(), "{second_client:?}");
    drop(second);
    std::fs::remove_dir(&second_root).expect("remove empty second session root");

    drop(session);
    assert!(!owned_session_root.exists());
    std::fs::remove_dir(&root).expect("remove exact empty contract root");
}

#[test]
fn test_plan_injects_display_session_environment() {
    let scenario = GuiScenario::new("startup-smoke", "crates/romacs-gui-tests/tests/fixtures/romacs-face-test.el");
    let plan = GuiTestPlan::new(
        GuiBackend::LinuxWayland,
        PathBuf::from("/repo"),
        PathBuf::from("/repo/target/romacs-gui-tests"),
        scenario,
    )
    .with_env("XDG_RUNTIME_DIR", "/fixture/romacs-wayland")
    .with_env("WAYLAND_DISPLAY", "romacs-gui-tests");
    let command = plan.command_spec();

    assert_eq!(command.env_value("WINIT_UNIX_BACKEND"), Some("wayland"));
    assert_eq!(
        command.env_value("XDG_RUNTIME_DIR"),
        Some("/fixture/romacs-wayland")
    );
    assert_eq!(
        command.env_value("WAYLAND_DISPLAY"),
        Some("romacs-gui-tests")
    );
}

#[test]
fn test_plan_can_override_program_path() {
    let scenario = GuiScenario::new("startup-smoke", "crates/romacs-gui-tests/tests/fixtures/romacs-face-test.el");
    let plan = GuiTestPlan::new(
        GuiBackend::LinuxWayland,
        PathBuf::from("/repo"),
        PathBuf::from("/repo/target/romacs-gui-tests"),
        scenario,
    )
    .with_program("/fixture/gui-program");

    assert_eq!(
        plan.command_spec().program,
        PathBuf::from("/fixture/gui-program")
    );
}

#[test]
fn test_plan_can_drive_an_init_directory_startup_surface() {
    let scenario = GuiScenario::new("startup-lifecycle", "/repo/fixtures/init/init.el");
    let plan = GuiTestPlan::new(
        GuiBackend::LinuxX11,
        PathBuf::from("/repo"),
        PathBuf::from("/repo/target/romacs-gui-tests"),
        scenario,
    )
    .with_args(["--init-directory", "/repo/fixtures/init"]);

    assert_eq!(
        plan.command_spec().args,
        vec!["--init-directory", "/repo/fixtures/init"]
    );
}

#[test]
fn test_plan_materializes_json_manifest_artifact() {
    let workspace_root = romacs_infra::workspace_root();
    let artifact_root = workspace_root.join("target/romacs-gui-tests");
    let artifacts = GuiArtifactSet::new(&artifact_root, GuiBackend::LinuxWayland, "startup-smoke");
    let _ = std::fs::remove_file(&artifacts.json);

    let scenario = GuiScenario::new("startup-smoke", "crates/romacs-gui-tests/tests/fixtures/romacs-face-test.el");
    let plan = GuiTestPlan::new(
        GuiBackend::LinuxWayland,
        &workspace_root,
        &artifact_root,
        scenario,
    );

    let written = plan.write_manifest().expect("manifest should be written");
    let manifest = std::fs::read_to_string(&written.json).expect("manifest should be readable");

    assert_eq!(written.json, artifacts.json);
    assert!(!written.png.exists());
    assert!(manifest.contains(r##""status":"planned""##));
    assert!(manifest.contains(r##""backend":"linux-wayland""##));
    assert!(manifest.contains(r##""runner":"weston-headless""##));
    assert!(manifest.contains(&format!(r##""program":"{}""##, "emacs")));
    assert!(manifest.contains(r##""expected_artifacts":"##));
    assert!(manifest.contains(&format!(r##""png":"{}""##, artifacts.png.display())));
}

#[test]
fn run_with_runner_writes_ai_readable_result_artifacts() {
    let workspace_root = workspace_root();
    let artifact_root = workspace_root.join("target/romacs-gui-tests");
    let artifacts = GuiArtifactSet::new(&artifact_root, GuiBackend::LinuxWayland, "runner-success");
    let _ = std::fs::remove_file(&artifacts.json);
    let _ = std::fs::remove_file(&artifacts.png);
    let _ = std::fs::remove_file(&artifacts.stderr);
    let _ = std::fs::remove_file(&artifacts.stdout);

    let plan = GuiTestPlan::new(
        GuiBackend::LinuxWayland,
        &workspace_root,
        &artifact_root,
        GuiScenario::new("runner-success", "crates/romacs-gui-tests/tests/fixtures/romacs-face-test.el"),
    );
    let mut runner = FakeRunner {
        output: GuiCommandOutput {
            exit_code: Some(0),
            timed_out: false,
            stdout: "ready\n".to_string(),
            stderr: "Debug surface readback: bottom_band_avg=(1.0, 2.0, 3.0, 4.0)\n".to_string(),
        },
        create_png: true,
        gui_state: None,
    };

    let result = plan
        .run_with(
            &mut runner,
            GuiRunOptions::with_timeout(Duration::from_secs(1)),
        )
        .expect("runner result should be written");
    let manifest = std::fs::read_to_string(&artifacts.json).expect("result json should exist");
    let stderr = std::fs::read_to_string(&artifacts.stderr).expect("stderr log should exist");
    let stdout = std::fs::read_to_string(&artifacts.stdout).expect("stdout log should exist");

    assert_eq!(result.status, GuiRunStatus::Passed);
    assert_eq!(result.png_bytes, Some(7));
    assert_eq!(result.stderr_bytes, stderr.len() as u64);
    assert_eq!(result.stdout_bytes, stdout.len() as u64);
    assert!(manifest.contains(r##""status":"passed""##));
    assert!(manifest.contains(r##""png_exists":true"##));
    assert!(manifest.contains(r##""readback_diagnostics":["Debug surface readback:"##));
    assert!(stderr.contains("bottom_band_avg"));
}

#[test]
fn run_with_runner_reports_missing_png_as_failed_text_result() {
    let workspace_root = workspace_root();
    let artifact_root = workspace_root.join("target/romacs-gui-tests");
    let artifacts = GuiArtifactSet::new(&artifact_root, GuiBackend::LinuxWayland, "runner-no-png");
    let _ = std::fs::remove_file(&artifacts.json);
    let _ = std::fs::remove_file(&artifacts.png);
    let _ = std::fs::remove_file(&artifacts.stderr);

    let plan = GuiTestPlan::new(
        GuiBackend::LinuxWayland,
        &workspace_root,
        &artifact_root,
        GuiScenario::new("runner-no-png", "crates/romacs-gui-tests/tests/fixtures/romacs-face-test.el"),
    );
    let mut runner = FakeRunner {
        output: GuiCommandOutput {
            exit_code: Some(0),
            timed_out: false,
            stdout: String::new(),
            stderr: "renderer exited without readback\n".to_string(),
        },
        create_png: false,
        gui_state: None,
    };

    let result = plan
        .run_with(
            &mut runner,
            GuiRunOptions::with_timeout(Duration::from_secs(1)),
        )
        .expect("runner result should be written");
    let manifest = std::fs::read_to_string(&artifacts.json).expect("result json should exist");

    assert_eq!(result.status, GuiRunStatus::Failed);
    assert_eq!(result.png_bytes, None);
    assert!(manifest.contains(r##""status":"failed""##));
    assert!(manifest.contains(r##""png_exists":false"##));
    assert!(manifest.contains("PNG artifact was not generated"));
}

#[test]
fn run_with_runner_treats_timeout_after_png_as_successful_capture() {
    let workspace_root = workspace_root();
    let artifact_root = workspace_root.join("target/romacs-gui-tests");
    let artifacts = GuiArtifactSet::new(
        &artifact_root,
        GuiBackend::LinuxWayland,
        "runner-timeout-png",
    );
    let _ = std::fs::remove_file(&artifacts.json);
    let _ = std::fs::remove_file(&artifacts.png);
    let _ = std::fs::remove_file(&artifacts.stderr);

    let plan = GuiTestPlan::new(
        GuiBackend::LinuxWayland,
        &workspace_root,
        &artifact_root,
        GuiScenario::new("runner-timeout-png", "crates/romacs-gui-tests/tests/fixtures/romacs-face-test.el"),
    );
    let mut runner = FakeRunner {
        output: GuiCommandOutput {
            exit_code: None,
            timed_out: true,
            stdout: String::new(),
            stderr: "First-frame surface readback: ok\n".to_string(),
        },
        create_png: true,
        gui_state: None,
    };

    let result = plan
        .run_with(
            &mut runner,
            GuiRunOptions::with_timeout(Duration::from_secs(1)),
        )
        .expect("runner result should be written");
    let manifest = std::fs::read_to_string(&artifacts.json).expect("result json should exist");

    assert_eq!(result.status, GuiRunStatus::Passed);
    assert!(result.timed_out);
    assert!(manifest.contains(r##""status":"passed""##));
    assert!(manifest.contains(r##""timed_out":true"##));
}

#[test]
fn run_with_runner_includes_fixture_visible_text_snapshot() {
    let workspace_root = workspace_root();
    let artifact_root = workspace_root.join("target/romacs-gui-tests");
    let artifacts =
        GuiArtifactSet::new(&artifact_root, GuiBackend::LinuxWayland, "runner-gui-state");
    let _ = std::fs::remove_file(&artifacts.json);
    let _ = std::fs::remove_file(&artifacts.png);
    let _ = std::fs::remove_file(&artifacts.stderr);
    let _ = std::fs::remove_file(&artifacts.gui_state);

    let plan = GuiTestPlan::new(
        GuiBackend::LinuxWayland,
        &workspace_root,
        &artifact_root,
        GuiScenario::new("runner-gui-state", "crates/romacs-gui-tests/tests/fixtures/romacs-face-test.el"),
    );
    let mut runner = FakeRunner {
        output: GuiCommandOutput {
            exit_code: Some(0),
            timed_out: false,
            stdout: String::new(),
            stderr: "First-frame surface readback: ok\n".to_string(),
        },
        create_png: true,
        gui_state: Some(r##"{"buffer_name":"*romacs-gui-smoke*","visible_text":"Romacs GUI smoke line 00\nRomacs GUI smoke line 01\n"}"##.to_string()),
    };

    let result = plan
        .run_with(
            &mut runner,
            GuiRunOptions::with_timeout(Duration::from_secs(1)),
        )
        .expect("runner result should be written");
    let manifest = std::fs::read_to_string(&artifacts.json).expect("result json should exist");

    assert!(result.gui_state_bytes.unwrap_or_default() > 0);
    assert!(manifest.contains(r##""gui_state":"##));
    assert!(manifest.contains(r##""buffer_name":"*romacs-gui-smoke*""##));
    assert!(manifest.contains("Romacs GUI smoke line 00"));
}

fn workspace_root() -> PathBuf {
    romacs_infra::workspace_root()
}

struct FakeRunner {
    output: GuiCommandOutput,
    create_png: bool,
    gui_state: Option<String>,
}

impl GuiCommandRunner for FakeRunner {
    fn run(
        &mut self,
        _command: &romacs_gui_tests::CommandSpec,
        artifacts: &GuiArtifactSet,
        _options: &GuiRunOptions,
    ) -> std::io::Result<GuiCommandOutput> {
        if self.create_png {
            std::fs::create_dir_all(artifacts.png.parent().expect("png should have parent"))?;
            std::fs::write(&artifacts.png, b"not png")?;
        }
        if let Some(gui_state) = &self.gui_state {
            std::fs::create_dir_all(
                artifacts
                    .gui_state
                    .parent()
                    .expect("gui state should have parent"),
            )?;
            std::fs::write(&artifacts.gui_state, gui_state)?;
        }
        Ok(self.output.clone())
    }
}

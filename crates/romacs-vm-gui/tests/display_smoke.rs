//! Live X11 (Xvfb) and Wayland (headless labwc) editor display smoke tests:
//! verify backend class, terminal name, native clipboard round-trip, and
//! compositor/window-manager resize on the real `romacs-vm-gui` binary.

#![cfg(target_os = "linux")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use romacs_infra::display::{DisplaySession, start_labwc, start_xvfb};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt, MapState};
use x11rb::reexports::x11rb_protocol::parse_display::parse_display;
use x11rb::rust_connection::{DefaultStream, RustConnection};

fn read_xauth_string(bytes: &mut &[u8]) -> io::Result<Vec<u8>> {
    if bytes.len() < 2 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated Xauthority length"));
    }
    let len = usize::from(u16::from_be_bytes([bytes[0], bytes[1]]));
    *bytes = &bytes[2..];
    if bytes.len() < len {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated Xauthority field"));
    }
    let (field, rest) = bytes.split_at(len);
    *bytes = rest;
    Ok(field.to_vec())
}

fn connect_x11(display: &str, authority: &Path) -> Result<(RustConnection, usize), Box<dyn std::error::Error>> {
    let raw = std::fs::read(authority)?;
    let mut cursor = raw.as_slice();
    if cursor.len() < 2 {
        return Err("empty Xauthority".into());
    }
    cursor = &cursor[2..]; // family
    let _address = read_xauth_string(&mut cursor)?;
    let _number = read_xauth_string(&mut cursor)?;
    let auth_name = read_xauth_string(&mut cursor)?;
    let auth_data = read_xauth_string(&mut cursor)?;

    let parsed = parse_display(Some(display))?;
    let screen = usize::from(parsed.screen);
    let mut last_err = None;
    for addr in parsed.connect_instruction() {
        match DefaultStream::connect(&addr) {
            Ok((stream, _)) => {
                let conn = RustConnection::connect_to_stream_with_auth_info(
                    stream,
                    screen,
                    auth_name,
                    auth_data,
                )?;
                return Ok((conn, screen));
            }
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.map_or_else(|| "no X11 connect address".into(), Into::into))
}

fn editor_binary() -> PathBuf {
    std::path::absolute(env!("CARGO_BIN_EXE_romacs-vm-gui")).expect("resolve editor binary")
}

fn wtype() -> PathBuf {
    std::env::var_os("ROMACS_TEST_WTYPE").map_or_else(|| "wtype".into(), PathBuf::from)
}

fn tool_present(program: &Path) -> bool {
    !matches!(
        Command::new(program)
            .arg("--help")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
        Err(error) if error.kind() == io::ErrorKind::NotFound
    )
}

fn editor_smoke(
    binary: &Path,
    root: &Path,
    session: &DisplaySession,
    class: &str,
    display: &str,
    resize: impl FnOnce(u32) -> Result<(), Box<dyn std::error::Error>>,
) {
    let workspace = romacs_infra::workspace_root();
    let fixture = romacs_infra::crate_root!().join("tests/fixtures/display-smoke.el");
    let log_path = root.join("editor.log");
    let log = std::fs::File::create(&log_path).unwrap();
    let mut child = session
        .isolated_command(root, "timeout")
        .unwrap()
        .args(["--kill-after=5", "90"])
        .arg(binary)
        .args(["-Q", "--loadup", "--geometry", "640x480", "-l"])
        .arg(fixture)
        .env("ROMACS_RUNTIME_ROOT", workspace)
        .env("ROMACS_WORLD", "off")
        .env("ROMACS_SMOKE_CLASS", class)
        .env("ROMACS_SMOKE_DISPLAY", display)
        .env("ROMACS_SMOKE_WTYPE", wtype())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .expect("launch editor smoke");
    let ready = root.join("display-smoke-ready");
    let started = Instant::now();
    let resize_result = loop {
        if let Ok(width) = std::fs::read_to_string(&ready)
            && let Ok(width) = width.trim().parse()
        {
            break resize(width);
        }
        if child.try_wait().unwrap().is_some() {
            break Err("editor exited before the resize".into());
        }
        if started.elapsed() >= Duration::from_secs(80) {
            break Err("editor did not request a native resize".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let status = child.wait().expect("reap editor smoke");
    assert!(
        status.success(),
        "{class} editor exited {status}\n{}",
        std::fs::read_to_string(log_path).unwrap_or_default()
    );
    resize_result.expect("request native resize");
    assert_eq!(
        std::fs::read_to_string(root.join("display-smoke-result")).unwrap(),
        "inserted, pasted, resized\n"
    );
}

#[test]
fn x11_editor_smoke_inserts_pastes_and_resizes() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let explicit_display_tools = std::env::var_os("ROMACS_DISPLAY_TOOLS").is_some();
    let session = match start_xvfb(root.path()) {
        Ok(session) => session,
        Err(error) if !explicit_display_tools && error.kind() == io::ErrorKind::NotFound => {
            let _ = writeln!(io::stderr(), "skipped: {error}");
            return;
        }
        Err(error) => panic!("start isolated Xvfb: {error}"),
    };
    let display = session
        .env()
        .iter()
        .find_map(|(key, value)| (key == "DISPLAY").then_some(value.as_str()))
        .expect("Xvfb session publishes DISPLAY");
    let authority = session
        .env()
        .iter()
        .find_map(|(key, value)| (key == "XAUTHORITY").then_some(PathBuf::from(value)))
        .expect("Xvfb session publishes XAUTHORITY");
    let binary = editor_binary();
    editor_smoke(
        &binary,
        root.path(),
        &session,
        "GdkX11Display",
        display,
        |before| {
            let (x, screen) = connect_x11(display, &authority)?;
            let tree = x.query_tree(x.setup().roots[screen].root)?.reply()?;
            let mut framed = Vec::new();
            for window in tree.children {
                if x.get_window_attributes(window)?.reply()?.map_state == MapState::VIEWABLE
                    && u32::from(x.get_geometry(window)?.reply()?.width) == before
                {
                    framed.push(window);
                }
            }
            let [window] = framed.as_slice() else {
                return Err(format!(
                    "Expected one visible {before}px X11 window, found {framed:?}"
                )
                .into());
            };
            x.configure_window(*window, &ConfigureWindowAux::new().width(before + 160))?
                .check()?;
            Ok(())
        },
    );
}

#[test]
fn wayland_editor_smoke_inserts_pastes_and_resizes() {
    let explicit_wtype = std::env::var_os("ROMACS_TEST_WTYPE").is_some();
    let wtype_bin = wtype();
    if !tool_present(&wtype_bin) {
        assert!(
            !explicit_wtype,
            "ROMACS_TEST_WTYPE points to missing wtype: {}",
            wtype_bin.display()
        );
        let _ = writeln!(io::stderr(), "skipped: wtype not found ({})", wtype_bin.display());
        return;
    }
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let config = concat!(
        "<labwc_config><core><xwayland>no</xwayland></core>",
        "<keyboard><keybind key=\"C-F11\"><action name=\"ToggleMaximize\"/></keybind></keyboard>",
        "</labwc_config>",
    );
    let explicit_labwc = std::env::var_os("ROMACS_TEST_LABWC").is_some();
    let session = match start_labwc(root.path(), config) {
        Ok(session) => session,
        Err(error) if !explicit_labwc && error.kind() == io::ErrorKind::NotFound => {
            let _ = writeln!(io::stderr(), "skipped: labwc not found ({error})");
            return;
        }
        Err(error) => panic!("start isolated headless labwc: {error}"),
    };
    let display = session
        .env()
        .iter()
        .find_map(|(key, value)| (key == "WAYLAND_DISPLAY").then_some(value.as_str()))
        .expect("labwc session publishes WAYLAND_DISPLAY");
    let binary = editor_binary();
    editor_smoke(
        &binary,
        root.path(),
        &session,
        "GdkWaylandDisplay",
        display,
        |_| {
            let status = session
                .isolated_command(root.path(), "timeout")?
                .arg("5")
                .arg(&wtype_bin)
                .args(["-M", "ctrl", "-k", "F11", "-m", "ctrl"])
                .status()?;
            if !status.success() {
                return Err(format!("wtype resize binding exited {status}").into());
            }
            Ok(())
        },
    );
}

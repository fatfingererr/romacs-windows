//! The helper's command line.
//!
//! A session starts the helper as `romacs-browser --control-fd N --profile
//! DIR [--headless]`. Every other argument, such as the `--type=...`
//! switches Chromium starts its subprocesses with, is CEF's. A subprocess
//! has none of ours.

use std::ffi::OsString;
use std::path::PathBuf;

/// The switches `--headless` gives CEF: Chromium's headless Ozone platform,
/// with GL drawn by ANGLE on `SwiftShader`, on the CPU. Without the second,
/// the GPU process looks for an X display it must not use, fails, and is
/// restarted until Chromium gives up on it.
pub const HEADLESS: [&str; 2] = ["--ozone-platform=headless", "--use-angle=swiftshader"];

/// What a session asks of the browser process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    /// The control socket's descriptor.
    pub control_fd: i32,
    /// CEF's root cache directory: the profile, locked while in use.
    pub profile: PathBuf,
    /// Render with no display at all ([`HEADLESS`]).
    pub headless: bool,
}

/// A command line split between the helper and CEF.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    /// The session's arguments; `None` in a subprocess.
    pub ours: Option<Args>,
    /// The program name and every argument that is not ours.
    pub cef: Vec<OsString>,
}

/// Split ARGV, the program name first.
///
/// # Errors
/// One of `--control-fd` and `--profile` without the other, or without its
/// value, or a descriptor that is not a number.
pub fn parse(argv: impl IntoIterator<Item = OsString>) -> Result<Invocation, String> {
    let mut argv = argv.into_iter();
    let mut cef: Vec<OsString> = argv.next().into_iter().collect();
    let (mut control_fd, mut profile, mut headless) = (None, None, false);
    while let Some(arg) = argv.next() {
        match arg.to_str() {
            Some("--control-fd") => {
                let value = argv.next().ok_or("--control-fd needs a descriptor")?;
                control_fd = Some(value.to_str().and_then(|n| n.parse::<i32>().ok()).filter(|n| *n >= 0)
                    .ok_or_else(|| format!("--control-fd: {} is not a descriptor", value.to_string_lossy()))?);
            }
            Some("--profile") => profile = Some(PathBuf::from(argv.next().ok_or("--profile needs a directory")?)),
            Some("--headless") => headless = true,
            _ => cef.push(arg),
        }
    }
    let ours = match (control_fd, profile) {
        (Some(control_fd), Some(profile)) => Some(Args { control_fd, profile, headless }),
        (None, None) if !headless => None,
        _ => return Err("the browser process needs both --control-fd N and --profile DIR".into()),
    };
    Ok(Invocation { ours, cef })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(line: &str) -> Result<Invocation, String> { parse(line.split(' ').map(OsString::from)) }

    #[test]
    fn a_session_command_line_is_ours() {
        let invocation = split("helper --control-fd 3 --profile /p --headless --lang=fr").expect("parsed");
        assert_eq!(invocation.ours, Some(Args { control_fd: 3, profile: "/p".into(), headless: true }));
        assert_eq!(invocation.cef, ["helper", "--lang=fr"]);
    }

    #[test]
    fn a_subprocess_command_line_is_all_cef() {
        let invocation = split("helper --type=renderer --lang=fr").expect("parsed");
        assert_eq!(invocation.ours, None);
        assert_eq!(invocation.cef, ["helper", "--type=renderer", "--lang=fr"]);
    }

    #[test]
    fn half_a_session_command_line_is_refused() {
        assert!(split("helper --control-fd 3").is_err());
        assert!(split("helper --profile /p").is_err());
        assert!(split("helper --control-fd x --profile /p").is_err());
        assert!(split("helper --headless").is_err());
    }
}

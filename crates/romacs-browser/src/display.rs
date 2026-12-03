//! The display a framed helper's Chromium draws for: a Wayland endpoint of
//! the helper's own, on a thread of the browser process.
//!
//! Chromium's Ozone Wayland platform wants a compositor to start, though a
//! windowless page never makes a surface. The endpoint gives it the least
//! that starts: the globals it checks, one ready 1×1 output, and DMA-BUF
//! feedback that names the session's GPU and the formats that GPU can
//! sample, from the session's `Request::Display`. The helper runs no GPU
//! code of its own. Chromium's GPU process allocates each frame from those
//! formats, and CEF hands it to the helper as DMA-BUF planes.
//!
//! The rest of the helper sees only this seam: [`bind`] an endpoint, read
//! its socket, [`BoundDisplay::serve`] it, and the [`switches`] that point
//! Chromium at the render node.

mod wayland;

use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};

/// An endpoint listening at its socket, not yet serving, so that the
/// helper can point Chromium at it before any thread runs.
pub struct BoundDisplay {
    bound: wayland::Bound,
    socket: PathBuf,
    dir: PrivateDir,
}

/// A serving endpoint. Dropping it stops its thread and removes its
/// private directory, socket and all.
pub struct DisplayEndpoint {
    _server: wayland::Server,
    socket: PathBuf,
    _dir: PrivateDir,
}

/// Bind an endpoint whose DMA-BUF feedback names `render_node` (a `dev_t`)
/// and `formats`, each a (fourcc, modifier), in a fresh directory only this
/// user can enter.
///
/// # Errors
/// No format, more than the feedback can index, or the directory or the
/// socket cannot be made.
pub fn bind(render_node: u64, formats: &[(u32, u64)]) -> Result<BoundDisplay, String> {
    let table = wayland::Table::new(formats)?;
    let dir = PrivateDir::new().map_err(|error| format!("the display's directory: {error}"))?;
    let socket = dir.0.join("wayland-0");
    let bound = wayland::bind(&socket, render_node, table)?;
    Ok(BoundDisplay { bound, socket, dir })
}

impl BoundDisplay {
    /// The endpoint's socket, an absolute path: Chromium's `WAYLAND_DISPLAY`.
    #[must_use]
    pub fn socket(&self) -> &Path { &self.socket }

    /// Serve on a thread of the endpoint's own.
    ///
    /// # Errors
    /// The thread cannot be made.
    pub fn serve(self) -> Result<DisplayEndpoint, String> {
        Ok(DisplayEndpoint { _server: self.bound.serve()?, socket: self.socket, _dir: self.dir })
    }
}

impl DisplayEndpoint {
    #[must_use]
    pub fn socket(&self) -> &Path { &self.socket }
}

/// A directory of mode 0700 for the endpoint's socket, removed when
/// dropped.
struct PrivateDir(PathBuf);

impl PrivateDir {
    /// A new one, named for this process, where `private_dir` puts it.
    fn new() -> io::Result<Self> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        let dir = private_dir(runtime, &std::env::temp_dir(), std::process::id());
        // One left by a process of the same id that died is stale.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Self(dir))
    }
}

/// The private directory of process PID's endpoint: under RUNTIME, the
/// user's runtime directory, unless there is none or the socket's path in
/// it would not fit `sun_path` (108 bytes with its NUL), as under a long
/// one; then under TMP, the temporary directory.
fn private_dir(runtime: Option<PathBuf>, tmp: &Path, pid: u32) -> PathBuf {
    let name = format!("romacs-browser-{pid}");
    let fits = |dir: &PathBuf| dir.join(&name).join("wayland-0").as_os_str().len() < 108;
    runtime.filter(fits).unwrap_or_else(|| tmp.to_path_buf()).join(name)
}

impl Drop for PrivateDir {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

/// The render node whose device number is DEV, as `/dev/dri/renderDN`.
///
/// # Errors
/// No render node has that number.
pub fn render_node(dev: u64) -> Result<PathBuf, String> {
    let entries = std::fs::read_dir("/dev/dri").map_err(|error| format!("/dev/dri: {error}"))?;
    entries.filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
        .find(|entry| std::fs::metadata(entry.path()).is_ok_and(|meta| meta.file_type().is_char_device() && meta.rdev() == dev))
        .map(|entry| entry.path())
        .ok_or_else(|| format!("no render node in /dev/dri is device {}:{}", rustix::fs::major(dev), rustix::fs::minor(dev)))
}

/// The switches that have Chromium draw on Wayland with ANGLE on Vulkan, on
/// the GPU of NODE.
#[must_use]
pub fn switches(node: &Path) -> Vec<String> {
    let mut switches: Vec<String> = ["--ozone-platform=wayland", "--enable-gpu", "--use-gl=angle", "--use-angle=vulkan"]
        .map(str::to_owned).into();
    switches.push(format!("--render-node-override={}", node.display()));
    switches
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The endpoint goes under the runtime directory, else, when there is
    /// none or its socket would not fit a socket address there, under the
    /// temporary directory.
    #[test]
    fn the_endpoint_goes_where_its_socket_fits() {
        let tmp = Path::new("/tmp");
        assert_eq!(private_dir(Some("/run/user/1000".into()), tmp, 7), PathBuf::from("/run/user/1000/romacs-browser-7"));
        assert_eq!(private_dir(None, tmp, 7), PathBuf::from("/tmp/romacs-browser-7"));
        let long = PathBuf::from(format!("/{}", "r".repeat(90)));
        assert_eq!(private_dir(Some(long), tmp, 7), PathBuf::from("/tmp/romacs-browser-7"));
    }

    #[test]
    fn a_device_that_is_no_render_node_is_refused() {
        let error = render_node(u64::MAX).expect_err("no such node");
        assert!(error.contains("render node") || error.contains("/dev/dri"), "{error}");
    }

    #[test]
    fn the_switches_name_the_node() {
        assert!(switches(Path::new("/dev/dri/renderD129")).contains(&"--render-node-override=/dev/dri/renderD129".to_owned()));
    }

    #[test]
    fn an_endpoint_serves_from_a_private_directory_until_dropped() {
        let bound = bind(0, &[(u32::from_le_bytes(*b"AR24"), 0)]).expect("bound");
        let socket = bound.socket().to_owned();
        let endpoint = bound.serve().expect("serving");
        let dir = socket.parent().expect("a directory").to_owned();
        assert!(socket.is_absolute());
        assert_eq!(std::fs::metadata(&dir).expect("dir").mode() & 0o777, 0o700);
        assert!(std::fs::metadata(&socket).expect("socket").file_type().is_socket());
        assert!(std::os::unix::net::UnixStream::connect(&socket).is_ok());
        drop(endpoint);
        assert!(!dir.exists());
    }

    #[test]
    fn an_endpoint_needs_a_format() {
        assert!(bind(0, &[]).is_err());
    }
}

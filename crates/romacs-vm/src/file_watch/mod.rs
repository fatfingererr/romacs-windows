//! Native file watcher (V26): one kernel watch per directory, basename
//! routing, rename pairing on a dedicated watcher thread, and synchronous
//! add/remove/valid on main.
#[cfg_attr(windows, path = "inotify_windows.rs")]
mod inotify;
#[cfg_attr(all(windows, not(test)), expect(dead_code, reason = "nothing is watched there yet; the table's own tests run"))]
pub(crate) mod table;

pub(crate) use inotify::FileWatch;
pub(crate) use table::{Action, Client, Delivery, Spec, Target};

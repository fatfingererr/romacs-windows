//! `romacs-remote`: native multiplexed remote agent for Romacs.
//!
//! Subcommands:
//!   - `romacs-remote stdio` — speak `RMTR` framed binary RPC over stdin/stdout.
//!   - `romacs-remote daemon [--socket PATH]` — persistent Unix socket daemon.
//!   - `romacs-remote attach [--socket PATH]` — attach stdin/stdout to daemon.
//!   - `romacs-remote serve-tailscale [--bind IP] [--port PORT]` — direct
//!     WireGuard-encrypted Tailscale TCP listener with ephemeral token auth.
#![forbid(unsafe_code)]

use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use romacs_remote::server::{self, daemon};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let res = match args.first().map(String::as_str) {
        Some("stdio") => server::serve_stream(io::stdin(), io::stdout(), 1),
        Some("daemon") => {
            let sock = flag_value(&args, "--socket")
                .map_or_else(daemon::default_socket_path, PathBuf::from);
            daemon::run_daemon(&sock)
        }
        Some("attach") => {
            let sock = flag_value(&args, "--socket")
                .map_or_else(daemon::default_socket_path, PathBuf::from);
            daemon::attach_or_start(&sock)
        }
        Some("serve-tailscale") => {
            let bind = flag_value(&args, "--bind");
            let port = flag_value(&args, "--port")
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(0);
            let detach = args.iter().any(|a| a == "--daemon");
            if detach {
                daemon::ensure_tailscale_daemon(bind.as_deref(), port)
            } else {
                daemon::run_tailscale_direct(bind.as_deref(), port)
            }
        }
        Some("--version" | "-V") => {
            println!("romacs-remote {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => Err(usage()),
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("romacs-remote: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn flag_value(args: &[String], name: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
}

fn usage() -> String {
    "usage: romacs-remote stdio\n       romacs-remote daemon [--socket PATH]\n       romacs-remote attach [--socket PATH]\n       romacs-remote serve-tailscale [--bind IP] [--port PORT]".into()
}

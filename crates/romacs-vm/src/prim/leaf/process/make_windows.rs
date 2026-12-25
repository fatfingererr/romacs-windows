//! What makes a process or a pipe on Windows, and signals or ends one: a
//! child started with `CreateProcessW` on pipes, as Unix's
//! (`spawn.rs`) on its descriptors, and `call-process`'s child on its
//! input file and its output, and a local stream socket, listening or
//! connected, on the wait registry. A terminal and an Internet socket are
//! refused yet, with the `file-error` a failed one signals.
//!
//! A process asked for with a pseudoterminal gets pipes, as on Unix when no
//! pty can be allocated: `process-tty-name` then says nil.
#[expect(clippy::wildcard_imports, reason = "a part of the module above, split by system")]
use super::*;
use crate::subprocess::Address;
use crate::host::proc_windows;
use crate::subprocess::endpoint::{Endpoint, Registration};
use std::os::windows::io::OwnedHandle;

/// SIGKILL's number, which Windows's C library does not define.
const KILL: i32 = 9;

impl Leaf<'_> {
    /// WHAT, as "Processes are", refused as DOING, with DATA after the text.
    fn refused(&mut self, doing: &str, what: &str, data: Value) -> Fault {
        self.file_errno_data(doing, &crate::host::unavailable(what), data)
    }
    /// A source made of the registry's KEY, or the error of DOING.
    pub(in crate::prim::leaf) fn source(&mut self, key: std::io::Result<crate::subprocess::endpoint::WaitSource>, doing: &str) -> Result<Endpoint> {
        key.map(|key| Endpoint::Source(Registration(key))).map_err(|e| self.file_errno(doing, &e))
    }
    /// create_process: spawn ARGV (encoded strings, the program's absolute
    /// name first) with ENV in DIR, on pipes; STDERRPROC's pipe takes the
    /// child's standard error, else its output does. VERBATIM: the program
    /// is a shell Lisp names, a switch and one command taken as written.
    pub(crate) fn process_spawn(&mut self, proc: Value, argv: &[Vec<u8>], env: &[Vec<u8>], dir: &[u8], stderrproc: Value, verbatim: bool) -> Out {
        self.process(proc)?;
        let Some((program, args)) = argv.split_first() else { return Err(Fault::Error("No program to run".into())) };
        let input = proc_windows::pipe(false).map_err(|e| self.file_errno("Creating pipe", &e))?;
        let output = proc_windows::pipe(true).map_err(|e| self.file_errno("Creating pipe", &e))?;
        let error = self.stderr_end(stderrproc)?;
        let mut channel = Channel::default();
        channel.infd = Some(self.source(proc_windows::add_reader(output.ours), "Creating pipe")?);
        channel.outfd = Some(self.source(proc_windows::add_writer(input.ours), "Creating pipe")?);
        let run = self.intern("run");
        self.process_mut(proc).set(Slot::Status, run);
        let stdio = [&input.theirs, &output.theirs, error.as_ref().unwrap_or(&output.theirs)];
        let spec = proc_windows::Spawn { program, args, env, dir, stdio, verbatim, apart: false };
        let (pid, exit) = proc_windows::spawn(&spec).map_err(|e| self.file_errno("Spawning child process", &e))?;
        // The child's ends close here once it has its own, so the end of its output can come.
        drop((input.theirs, output.theirs, error));
        let exit = Registration(exit);
        let Ok(pid) = i32::try_from(pid) else {
            proc_windows::forget(pid);
            return Err(Fault::Error("A child's process id out of range".into()));
        };
        channel.pidfd = Some(Endpoint::Source(exit));
        channel.pid = pid;
        self.process_mut(proc).started(&mut channel, i64::from(pid), None, false, false);
        self.attach_channel(proc, channel);
        if let Some(c) = self.channel_mut(stderrproc) { c.child_stdout = None; }
        Ok(proc)
    }
    /// STDERRPROC's pipe's write end, a duplicate for the child, as Unix's
    /// spawn takes it: its own output end closed first.
    fn stderr_end(&mut self, stderrproc: Value) -> Result<Option<OwnedHandle>> {
        let end = self.channel_mut(stderrproc).and_then(|c| {
            c.outfd = None;
            c.child_stdin = None;
            c.child_stdout.as_ref().map(sp::dup)
        }).transpose().map_err(|e| self.file_errno("Creating pipe", &e))?;
        Ok(match end { Some(Endpoint::Handle(handle)) => Some(handle), _ => None })
    }
    /// create_pty: refused. Where Unix has no terminal to give, the process
    /// is made without one; here that would pass for a process.
    pub(crate) fn process_pty_only(&mut self, proc: Value) -> Out {
        self.process(proc)?;
        Err(self.refused("Opening pty", "Terminals are", Value::NIL))
    }
    /// make-pipe-process's two pipes: ours registered, the child's ends kept
    /// as plain handles (not inheritable) for a later child.
    pub(crate) fn process_pipe(&mut self, proc: Value) -> Out {
        let input = proc_windows::pipe(false).map_err(|e| self.file_errno("Creating pipe", &e))?;
        let output = proc_windows::pipe(true).map_err(|e| self.file_errno("Creating pipe", &e))?;
        let infd = self.source(proc_windows::add_reader(output.ours), "Creating pipe")?;
        let outfd = self.source(proc_windows::add_writer(input.ours), "Creating pipe")?;
        let channel = Channel {
            infd: Some(infd), outfd: Some(outfd),
            child_stdin: Some(Endpoint::Handle(input.theirs)), child_stdout: Some(Endpoint::Handle(output.theirs)),
            ..Channel::default()
        };
        self.attach_channel(proc, channel);
        Ok(proc)
    }
    /// The null device, as an output's end (`process_send_eof`).
    pub(super) fn open_null(&mut self) -> Result<Endpoint> {
        sp::null_end().map_err(|e| self.file_errno("Opening null device", &e))
    }
    /// The network half of make-network-process, as Unix's (`network.rs`)
    /// for a local stream socket, or a named pipe found through a file: listen
    /// (SERVER) or connect at its path, its sources in the wait registry. Returns (LOCAL REMOTE PORT), or
    /// (failed . ERROR) for a :nowait connection that failed. A :nowait one
    /// is connected here as well, and the wait sees it done at once. An
    /// Internet socket is refused, a :nowait one too, which a `failed' status
    /// would pass off as a connection that was tried.
    pub(crate) fn process_network(&mut self, proc: Value, server: bool, nowait: bool, target: Target, contact: Value) -> Out {
        self.process(proc)?;
        let doing = if server { "make server process failed" } else { "make client process failed" };
        let max = crate::host::LOCAL_SOCKET_PATH_MAX;
        let (name, made) = match target {
            Target::Pipe(name) => {
                let made = crate::host::file_path(name.clone())
                    .and_then(|file| if server { crate::host::listen_pipe(&file) } else { crate::host::connect_pipe(&file) });
                (name, made)
            }
            Target::Local(name) if name.len() > max =>
                return Err(Fault::Error(format!("Service name too long: {} ({} bytes, maximum {max})", String::from_utf8_lossy(&name), name.len()))),
            Target::Local(name) => {
                let made = crate::host::file_path(name.clone())
                    .and_then(|path| if server { crate::host::listen_local(&path) } else { crate::host::connect_local(&path) });
                (name, made)
            }
            Target::Inet { .. } => return Err(self.refused(doing, "Network connections are", contact)),
        };
        let key = match made {
            Ok(key) => key,
            Err(error) if server => return Err(self.file_errno("Cannot bind server socket", &error)),
            Err(error) => return self.client_failed(nowait, &error, contact),
        };
        // The channel holds the source first: whatever fails after closes it.
        let mut channel = Channel { infd: Some(Endpoint::Source(Registration(key))), ..Channel::default() };
        if !server { channel.outfd = Some(self.source(proc_windows::socket_writer(key), "Setting socket")?); }
        // A client's own name: none, as Linux gives an unnamed socket's; a server's, the path it was given.
        let own = if server { None } else { channel.infd.as_ref().and_then(|fd| sp::socket_address(fd.lend(), true).ok().flatten()) };
        let filter = self.process(proc)?.get(Slot::Filter);
        channel.reading = server || (filter != Value::TRUE && !nowait);
        if nowait { channel.connecting = Some(Vec::new()); }
        self.attach_channel(proc, channel);
        let path = self.address_lisp(Some(Address::Local(name)));
        if server { return Ok(self.list(&[path, Value::NIL, Value::NIL])); }
        let own = self.address_lisp(own);
        Ok(self.list(&[own, path, Value::NIL]))
    }
    /// A client connection that failed with ERROR: GNU's file error, which a
    /// :nowait connection takes as its `failed` status and another signals.
    fn client_failed(&mut self, nowait: bool, error: &std::io::Error, contact: Value) -> Out {
        let fault = self.file_errno_data("make client process failed", error, contact);
        match fault {
            Fault::Signal(condition, data) if nowait => {
                let failed = self.intern("failed");
                let error = self.cons(condition, data);
                Ok(self.cons(failed, error))
            }
            fault => Err(fault),
        }
    }
    /// call_process's child, as Unix's (`spawn.rs`): ARGV with ENV in
    /// DIR reading INFILE (a Lisp name, `null-device` too), its output to a
    /// pipe, the null device or a file made anew, its errors with it or to
    /// their own; in a job of its own. Its pid and output pipe; or None when
    /// the call does not WAIT (destination 0): its job lets go at once, so it
    /// outlives the call and this session, as Linux's, and the reaper of
    /// deleted children takes its exit. Its wait watches its exit by a
    /// source of its own (`host::pidfd_open`), the spawn's closed here.
    pub(in crate::prim::leaf) fn call_process_spawn(&mut self, call: CallSpec) -> Result<Option<(i32, Option<Endpoint>)>> {
        let CallSpec { argv, env, dir, infile, output, error, wait, verbatim } = call;
        let (argv, env, dir, infile) = (&argv[..], &env[..], &dir[..], &infile[..]);
        let Some((program, rest)) = argv.split_first() else { return Err(Fault::Error("No program to run".into())) };
        let input = crate::host::file_path(infile.to_vec()).and_then(|path| proc_windows::child_input(&path)).map_err(|e| {
            let name = self.make_string(infile.to_vec(), false);
            self.file_errno_value("Opening process input file", &e, name)
        })?;
        let mut reader = None;
        let out = if let Some(handle) = self.child_output(output, "Opening process output file")? { handle } else {
            let pipe = proc_windows::pipe(true).map_err(|e| self.file_errno("Creating process pipe", &e))?;
            reader = Some(self.source(proc_windows::add_reader(pipe.ours), "Creating process pipe")?);
            pipe.theirs
        };
        let err = self.child_output(error, "Cannot redirect stderr")?;
        let stdio = [&input, &out, err.as_ref().unwrap_or(&out)];
        let spec = proc_windows::Spawn { program, args: rest, env, dir, stdio, verbatim, apart: !wait };
        let (pid, exit) = proc_windows::spawn(&spec).map_err(|e| self.file_errno("Spawning child process", &e))?;
        drop((input, out, err, Registration(exit)));
        let Ok(pid) = i32::try_from(pid) else {
            proc_windows::forget(pid);
            return Err(Fault::Error("A child's process id out of range".into()));
        };
        if !wait {
            proc_windows::let_go(pid.cast_unsigned());
            self.vm.subprocesses.deleted.push((pid, None));
            return Ok(None);
        }
        Ok(Some((pid, reader)))
    }
    /// A call-process child's output end for SPEC: the null device for a
    /// discard, the file SPEC names made anew (the error of WHAT if it
    /// cannot be), or None for the normal output stream.
    fn child_output(&mut self, spec: CallOutput, what: &str) -> Result<Option<OwnedHandle>> {
        Ok(match spec {
            CallOutput::Discard => Some(crate::host::open_output(r"\\.\NUL", crate::host::OpenOptions::new().write(true))
                .map_err(|e| self.file_errno("Opening null device", &e))?.into()),
            CallOutput::File(name) => Some(crate::host::file_path(name.clone())
                .and_then(|path| crate::host::open_output(path, crate::host::OpenOptions::new().write(true).create(true).truncate(true)))
                .map_err(|e| { let file = self.make_string(name, false); self.file_errno_value(what, &e, file) })?.into()),
            CallOutput::Output => None,
        })
    }
    /// process_send_signal: SIGNO to PROC's child, if it runs, through what
    /// Windows has for it (`subprocess::signal`): SIGINT is Ctrl-C on the
    /// child's own console. A signal with no counterpart, or an interrupt of
    /// a child with no console (a window program), is an error, never done
    /// another way.
    pub(crate) fn process_send_signal(&mut self, proc: Value, signo: i32, _: Value) -> Out {
        self.signal_target(proc)?;
        // Its pid is another machine's.
        if self.remote_try_signal(proc, signo).is_some() { return Ok(Value::NIL); }
        let (pid, alive) = { let p = self.process(proc)?; (p.pid, p.alive) };
        let pid = i32::try_from(pid).map_err(|_| Fault::Error("Invalid process ID".into()))?;
        if alive && let Err(error) = sp::signal(pid, signo) {
            if error.kind() == std::io::ErrorKind::Unsupported { return Err(Fault::Error(error.to_string())); }
            return Err(self.file_errno("Signalling a process", &error));
        }
        Ok(Value::NIL)
    }
    /// delete-process's kill of a real process: its job ended, its input
    /// aborted (a write in flight cancelled), its exit left to the reaper.
    pub(crate) fn process_kill_for_delete(&mut self, proc: Value) -> Result<bool> {
        let p = self.process_mut(proc);
        p.raw_status = None;
        let pid = p.pid;
        if std::mem::take(&mut p.alive) && self.remote_try_signal(proc, KILL).is_none() {
            let pid = i32::try_from(pid).map_err(|_| Fault::Error("Invalid process ID".into()))?;
            let _ = sp::signal(pid, KILL);
            if let Some(Some(Endpoint::Source(input))) = self.channel_mut(proc).map(|c| c.outfd.take()) {
                proc_windows::abort(input.0);
            }
            self.vm.subprocesses.deleted.push((pid, None));
        }
        if !self.process_infd(proc) { return Ok(false); }
        let status = self.process(proc)?.get(Slot::Status);
        let symbol = self.pair(status).map_or(status, |(head, _)| head);
        if symbol != self.intern("signal") && symbol != self.intern("exit") {
            let signal = self.intern("signal");
            let status = self.list(&[signal, Value::expect_fixnum(KILL)]);
            self.process_mut(proc).set(Slot::Status, status);
        }
        self.process_tick(proc);
        Ok(true)
    }
    /// Fset_process_window_size: a remote process's terminal; else nil, as on
    /// Unix for a process with no terminal.
    pub(crate) fn process_window_size(&mut self, proc: Value, height: u16, width: u16) -> Out {
        self.process(proc)?;
        Ok(self.remote_try_window_size(proc, width, height).unwrap_or(Value::NIL))
    }
}

//! The evaluator at work nearly all the time over spans none of which is a
//! stall: its loop goes round without waiting ([`input_taken`] ends each
//! pass's span), or a prompt's read in a command, a timer or a server's
//! request waits a moment each time round.  No stall says it, while its
//! timers, process output and a server's requests may starve.  The
//! watchdog judges the evaluator's work each [`LATEST`] window: one it
//! worked [`DUTY`] percent of is busy, and busy windows in a row are a busy
//! stretch.  From half of [`ONGOING`] into it the watchdog samples the
//! evaluator each [`LATEST`], keeping the newest [`BUSY_SAMPLES`]; past
//! [`ONGOING`] the stretch is said on stderr at [`said_due`]'s times, and
//! kept as the `ongoing` record the usage log takes at its end:
//!
//! ```text
//! {"kind":"busy","ms":MS,"cpu_ms":CPU,"passes":P,"idle_rounds":R,"waits":W,
//!  "samples":[[FUNCTION...],...],"sample_info":[{"at_ms":AT,"in":IN,...},...]}
//! ```
//!
//! MS is how long the stretch has gone on, CPU the evaluator's CPU time in
//! it (absent where its clock cannot be read), P the passes its loop took
//! input in without waiting, R the idle rounds (timers and process output)
//! it ran, W its waits, a prompt's included.  Waits and no idle rounds: the
//! evaluator went round a read inside something else, never back to its
//! loop's timers.  A sample is as a stall's, AT ms into the stretch, oldest
//! first.
use super::span::Span;
use super::{BUSY_SAMPLES, EPOCH, IDLE_ROUNDS, LATEST, ONGOING, PASSES, WAITS, said, stack, tick};
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// The percentage of a window the evaluator must work for it to be busy.
const DUTY: u64 = 90;

/// What the evaluator is in now, read off its thread.
pub(super) enum Glance {
    /// Blocked, or in a native primitive: the sample, at once.
    Now(Vec<String>, serde_json::Value),
    /// Running Lisp: an inspection must ask for its stack, labelled so.
    Ask(&'static str),
}

/// The evaluator's sample, AT ms into a stall or stretch: `waiting` (its
/// scheduler state and kernel `wchan`) when blocked, `native` in a
/// primitive (the active native), else Lisp to ask for: `lisp`, or `polled`
/// where its scheduler state cannot be read.
pub(super) fn glance(at: u64) -> Glance {
    let state = romacs_vm::host::stall_sample_state();
    let native = romacs_vm::stall_sample::current_native();
    let named = || native.map_or_else(Vec::new, |name| vec![name.to_owned()]);
    match &state {
        Some((ch, wchan)) if *ch != 'R' => {
            let mut info = serde_json::json!({"at_ms": at, "in": "waiting", "state": ch.to_string()});
            if !wchan.is_empty() { info["wchan"] = wchan.clone().into(); }
            Glance::Now(named(), info)
        }
        _ if native.is_some() => Glance::Now(named(), serde_json::json!({"at_ms": at, "in": "native"})),
        _ => Glance::Ask(if state.is_some() { "lisp" } else { "polled" }),
    }
}

/// A busy stretch as it is watched: when it began and the counts then,
/// how often it was said, the inspection asked and its label, when it last
/// sampled, and its newest samples with their info.
#[derive(Debug, Default)]
pub(super) struct Busy {
    since: u64,
    start: Counts,
    said: u32,
    asked: Option<(u64, &'static str)>,
    last: Option<Instant>,
    samples: VecDeque<(Vec<String>, serde_json::Value)>,
}

/// One window's end: its tick, the time worked until then, and the counts.
#[derive(Clone, Copy, Debug)]
struct Window {
    at: u64,
    worked: u64,
    counts: Counts,
}

/// The watchdog's view of the evaluator's work: the last window's end, the
/// busy stretch going on, and the stalls ended when that window began.
#[derive(Debug, Default)]
pub(super) struct Watch {
    window: Option<Window>,
    stretch: Option<Busy>,
    stalls: u64,
}

impl Watch {
    pub(super) const NONE: Self = Self { window: None, stretch: None, stalls: 0 };
}

impl Busy {
    /// Keep a sample, the oldest going past [`BUSY_SAMPLES`].
    fn keep(&mut self, frames: Vec<String>, info: serde_json::Value) {
        if self.samples.len() >= BUSY_SAMPLES { self.samples.pop_front(); }
        self.samples.push_back((frames, info));
    }

    /// Take the answer to the inspection asked, whichever span it was taken
    /// in: the stretch spans them all.
    fn collect(&mut self) {
        let Some((generation, label)) = self.asked else { return };
        let Some(answer) = romacs_vm::host::inspect_answer_since(generation) else { return };
        self.asked = None;
        let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&answer.json) else { return };
        let at_ms = EPOCH.get().map_or(0, |epoch| tick(answer.at, *epoch).saturating_sub(self.since) / 1_000_000);
        self.keep(stack(&parsed).0, serde_json::json!({"at_ms": at_ms, "in": label}));
    }

    /// Sample RAN ns into the stretch, once each [`LATEST`].
    fn sample(&mut self, ran: u64) {
        if self.last.is_some_and(|last| last.elapsed() < LATEST) { return; }
        self.last = Some(Instant::now());
        match glance(ran / 1_000_000) {
            Glance::Now(frames, info) => self.keep(frames, info),
            Glance::Ask(label) => if self.asked.is_none() {
                self.asked = Some((romacs_vm::host::inspect_raise(), label));
            },
        }
    }
}

/// What the evaluator's loop counted, and its CPU time in nanoseconds.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Counts {
    pub(super) cpu: Option<u64>,
    pub(super) passes: u64,
    pub(super) idle_rounds: u64,
    pub(super) waits: u64,
}

impl Counts {
    fn now() -> Self {
        Self {
            cpu: romacs_vm::host::stall_sample_cpu().map(|cpu| u64::try_from(cpu.as_nanos()).unwrap_or(u64::MAX)),
            passes: PASSES.load(Ordering::Relaxed),
            idle_rounds: IDLE_ROUNDS.load(Ordering::Relaxed),
            waits: WAITS.load(Ordering::Relaxed),
        }
    }

    /// What was counted since START.
    fn since(self, start: Self) -> Self {
        Self {
            cpu: self.cpu.zip(start.cpu).map(|(now, then)| now.saturating_sub(then)),
            passes: self.passes.saturating_sub(start.passes),
            idle_rounds: self.idle_rounds.saturating_sub(start.idle_rounds),
            waits: self.waits.saturating_sub(start.waits),
        }
    }
}

/// BUSY's record, NS into the stretch, with the COUNTS in it.
fn record(busy: &Busy, ns: u64, counts: Counts) -> String {
    let (samples, info): (Vec<_>, Vec<_>) = busy.samples.iter().cloned().unzip();
    let mut line = serde_json::json!({
        "kind": "busy", "ms": Duration::from_nanos(ns).as_millis(), "passes": counts.passes,
        "idle_rounds": counts.idle_rounds, "waits": counts.waits, "samples": samples, "sample_info": info,
    });
    if let Some(cpu) = counts.cpu { line["cpu_ms"] = (cpu / 1_000_000).into(); }
    line.to_string()
}

/// The window ending at SPAN's tick, judged once [`LATEST`] long: its
/// start and whether the evaluator worked [`DUTY`] percent of it.
fn judge(window: &mut Option<Window>, span: Span) -> Option<(Window, bool)> {
    let (at, worked) = (span.at, span.worked(span.at));
    let Some(then) = *window else {
        *window = Some(Window { at, worked, counts: Counts::now() });
        return None;
    };
    let length = at.saturating_sub(then.at);
    if Duration::from_nanos(length) < LATEST { return None; }
    *window = Some(Window { at, worked, counts: Counts::now() });
    Some((then, worked.saturating_sub(then.worked).saturating_mul(100) >= length.saturating_mul(DUTY)))
}

/// One look at the evaluator's work, SPAN read at its tick, no stall going
/// on: the busy stretch's record once past [`ONGOING`], said on stderr
/// when due.  A
/// stall that ended since the window began, seen running or not, is no
/// part of a stretch: the window and stretch go, the next judged afresh.
pub(super) fn look(watch: &mut Watch, span: Span) -> Option<String> {
    let at = span.at;
    if span.stalls != watch.stalls { *watch = Watch { stalls: span.stalls, ..Watch::NONE }; }
    match judge(&mut watch.window, span) {
        Some((_, false)) => watch.stretch = None,
        Some((then, true)) if watch.stretch.is_none() => {
            watch.stretch = Some(Busy { since: then.at, start: then.counts, ..Busy::default() });
        }
        _ => {}
    }
    let stretch = watch.stretch.as_mut()?;
    let ran = at.saturating_sub(stretch.since);
    stretch.collect();
    if Duration::from_nanos(ran) < ONGOING / 2 { return None; }
    stretch.sample(ran);
    if Duration::from_nanos(ran) < ONGOING { return None; }
    let line = record(stretch, ran, Counts::now().since(stretch.start));
    if said(&mut stretch.said, ran) { crate::stderr::line(&format!("romacs-stall: {line}")); }
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stretch_keeps_its_newest_samples() {
        let mut busy = Busy::default();
        for n in 0..BUSY_SAMPLES + 3 {
            busy.keep(vec![format!("f{n}")], serde_json::json!({"at_ms": n}));
        }
        assert_eq!(busy.samples.len(), BUSY_SAMPLES);
        assert_eq!(busy.samples.front().unwrap().0, ["f3"]);
        assert_eq!(busy.samples.back().unwrap().0, [format!("f{}", BUSY_SAMPLES + 2)]);
    }

    #[test]
    fn a_busy_record_says_how_long_how_many_passes_and_where() {
        let mut busy = Busy::default();
        busy.keep(vec!["read-event".into()], serde_json::json!({"at_ms": 9_000, "in": "lisp"}));
        let counts = Counts { cpu: Some(9_500_000_000), passes: 3, idle_rounds: 0, waits: 41_000 };
        let line: serde_json::Value = serde_json::from_str(&record(&busy, 12_345_000_000, counts)).unwrap();
        assert_eq!(line["kind"], "busy");
        assert_eq!(line["ms"], 12_345);
        let read = |key: &str| line[key].as_u64();
        assert_eq!([read("passes"), read("idle_rounds"), read("waits"), read("cpu_ms")], [Some(3), Some(0), Some(41_000), Some(9_500)]);
        assert_eq!(line["samples"], serde_json::json!([["read-event"]]));
        assert_eq!(line["sample_info"][0]["in"], "lisp");
        let unclocked: serde_json::Value = serde_json::from_str(&record(&busy, 1, Counts::default())).unwrap();
        assert!(unclocked.get("cpu_ms").is_none(), "no clock, no CPU: {unclocked}");
    }

    const SECOND: u64 = 1_000_000_000;

    /// Look each second from AT for SECONDS, the evaluator working WORK ns
    /// of each, waiting between: the last look's record.
    fn seconds(watch: &mut Watch, at: u64, seconds: u64, work: u64) -> Option<String> {
        let mut line = None;
        for second in 1..=seconds {
            super::super::BUSY.fetch_add(work, Ordering::Relaxed);
            line = look(watch, super::super::span::read_at(at + second * SECOND));
        }
        line
    }

    /// A loop that never waits: every window worked whole, a stretch from
    /// the first, said at [`ONGOING`]; a wait ends it.
    #[test]
    fn a_loop_that_never_waits_is_said_busy() {
        let _guard = super::super::lock_tests();
        let since = 1_000;
        super::super::SINCE.store(since, Ordering::Relaxed);
        let mut watch = Watch::default();
        assert!(look(&mut watch, super::super::span::read_at(since)).is_none());
        assert!(seconds(&mut watch, since, 9, 0).is_none(), "not yet said");
        assert!(watch.stretch.is_some());
        let line: serde_json::Value = serde_json::from_str(&seconds(&mut watch, since + 9 * SECOND, 1, 0).unwrap()).unwrap();
        assert_eq!((line["kind"].as_str(), line["ms"].as_u64()), (Some("busy"), Some(10_000)));
        assert_eq!(watch.stretch.as_ref().unwrap().said, 1, "said once at ONGOING");
        super::super::SINCE.store(0, Ordering::Relaxed);
        assert!(seconds(&mut watch, since + 10 * SECOND, 1, 0).is_none(), "it waited");
        assert!(watch.stretch.is_none());
    }

    /// A read inside a command or a server's request, waiting a moment each
    /// time round: busy all the same, its waits counted.  A prompt the user
    /// sits in is not.
    #[test]
    fn a_read_that_hardly_waits_is_busy_and_an_idle_prompt_is_not() {
        let _guard = super::super::lock_tests();
        super::super::SINCE.store(0, Ordering::Relaxed);
        let mut watch = Watch::default();
        look(&mut watch, super::super::span::read_at(SECOND));
        let line: serde_json::Value = serde_json::from_str(&seconds(&mut watch, SECOND, 11, 950_000_000).unwrap()).unwrap();
        assert_eq!(line["ms"].as_u64(), Some(11_000));
        let mut idle = Watch::default();
        look(&mut idle, super::super::span::read_at(SECOND));
        assert!(seconds(&mut idle, SECOND, 30, 10_000_000).is_none());
        assert!(idle.stretch.is_none());
    }
}

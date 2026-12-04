//! Command turns parked at their waits (`Vm::run_command_turn`): the host
//! keeps what each waits on, waits on them with its own input, and resumes
//! whichever is ready, in any order.
use std::collections::BTreeMap;
use std::os::fd::RawFd;
use std::time::Instant;

use romacs_core::{TurnId, Wait, Woke};

#[derive(Default)]
pub struct TurnWaits {
    next: u64,
    waits: BTreeMap<TurnId, Wait>,
}

impl TurnWaits {
    /// A fresh id for the next command's turn.
    pub fn next_id(&mut self) -> TurnId {
        self.next += 1;
        TurnId(self.next)
    }

    /// Turn ID parked at WAIT.
    pub fn park(&mut self, id: TurnId, wait: Wait) {
        self.waits.insert(id, wait);
    }

    pub fn is_empty(&self) -> bool {
        self.waits.is_empty()
    }

    /// Every waiting turn's descriptors, for the host's own wait.
    pub fn fds(&self) -> Vec<(RawFd, i16)> {
        self.waits.values().flat_map(|wait| match wait {
            Wait::Poll { fds, .. } => fds.clone(),
            Wait::Buffer(_) => Vec::new(),
        }).collect()
    }

    /// The earliest deadline among the waits.
    pub fn deadline(&self) -> Option<Instant> {
        self.waits.values().filter_map(|wait| match wait {
            Wait::Poll { deadline, .. } => *deadline,
            Wait::Buffer(_) => None,
        }).min()
    }

    /// The turns ready at NOW, taken out with what woke each: QUITS (C-g
    /// in their buffers) first, then each whose descriptors have events or
    /// whose deadline has passed.
    pub fn take_ready(&mut self, now: Instant, quits: &[TurnId]) -> Vec<(TurnId, Woke)> {
        let ready: Vec<(TurnId, Woke)> = self.waits.iter().filter_map(|(&id, wait)| {
            if quits.contains(&id) { return Some((id, Woke::Quit)); }
            let Wait::Poll { fds, deadline } = wait else { return None };
            let events = if fds.is_empty() { Vec::new() } else {
                romacs_vm::poll_now(fds).unwrap_or_else(|_| vec![libc::POLLERR; fds.len()])
            };
            (events.iter().any(|&event| event != 0) || deadline.is_some_and(|deadline| deadline <= now))
                .then(|| (id, Woke::Polled(if events.is_empty() { vec![0; fds.len()] } else { events })))
        }).collect();
        for (id, _) in &ready { self.waits.remove(id); }
        ready
    }

    /// Every waiting turn, taken out to be quit: the session ends.
    pub fn take_all(&mut self) -> Vec<TurnId> {
        std::mem::take(&mut self.waits).into_keys().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_turn_is_ready_at_its_deadline_or_quit_and_taken_once() {
        let mut waits = TurnWaits::default();
        let now = Instant::now();
        let (a, b, c) = (waits.next_id(), waits.next_id(), waits.next_id());
        waits.park(a, Wait::Poll { fds: Vec::new(), deadline: Some(now) });
        waits.park(b, Wait::Poll { fds: Vec::new(), deadline: Some(now + Duration::from_secs(60)) });
        waits.park(c, Wait::Poll { fds: Vec::new(), deadline: None });
        assert_eq!(waits.deadline(), Some(now));
        assert_eq!(waits.take_ready(now, &[c]), vec![(a, Woke::Polled(Vec::new())), (c, Woke::Quit)]);
        assert!(waits.take_ready(now, &[c]).is_empty(), "each is taken once");
        assert_eq!(waits.take_all(), vec![b]);
        assert!(waits.is_empty());
    }
}

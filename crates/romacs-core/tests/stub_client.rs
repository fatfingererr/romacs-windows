//! A stub Lisp client driven through the seam: typing, a command that waits,
//! a second command queued on its buffer, and the commit when the first ends.
//! The client keeps the buffer text, as `romacs-vm` does until step 5.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use romacs_core::claims::Claims;
use romacs_core::{BufferId, Busy, Core, Lisp, Step, Turn, TurnId, Wait, Woke};
use romacs_store::{Buffer, Insert, Op, Piece, Place, PropSet};

const A: BufferId = BufferId(1);

/// A client's buffer: its store text and its point.
struct Text {
    buffer: Buffer<()>,
    place: Place,
}

impl Text {
    fn new() -> Self {
        Self {
            buffer: Buffer::new(&Piece::plain(""), true),
            place: Place::whole(0),
        }
    }

    fn insert(&mut self, text: &str) {
        let piece = Piece::plain(text);
        let props = Arc::from([(piece.len(), PropSet::default())]);
        let at = self.place.point;
        let op = Op::Insert(Insert {
            at,
            piece,
            props,
            before_markers: false,
            moves_point: true,
        });
        self.buffer
            .apply(op, &mut self.place)
            .expect("insert at point");
    }

    fn string(&self) -> String {
        let text = self.buffer.text();
        String::from_utf8(text.bytes(0..text.len_bytes()).into_owned()).expect("UTF-8")
    }
}

/// What a stub command does: claim BUFFER, insert BEFORE, sleep if SLEEPS,
/// then insert AFTER.
#[derive(Clone, Copy)]
struct Plan {
    buffer: BufferId,
    before: &'static str,
    sleeps: bool,
    after: &'static str,
}

#[derive(Default)]
struct StubLisp {
    texts: BTreeMap<BufferId, Text>,
    plans: VecDeque<Plan>,
    running: BTreeMap<TurnId, Plan>,
    slept: BTreeSet<TurnId>,
}

impl StubLisp {
    fn step(&mut self, id: TurnId, core: &mut dyn Core) -> Step {
        let plan = self.running[&id];
        if core.claim(plan.buffer).is_err() {
            return Step::Waiting(Wait::Buffer(plan.buffer));
        }
        let text = self.texts.get_mut(&plan.buffer).expect("buffer");
        if plan.sleeps && self.slept.insert(id) {
            text.insert(plan.before);
            return Step::Waiting(Wait::Poll {
                fds: Vec::new(),
                deadline: Some(Instant::now()),
            });
        }
        if !plan.sleeps {
            text.insert(plan.before);
        }
        text.insert(plan.after);
        core.message(plan.after);
        self.running.remove(&id);
        Step::Done
    }
}

impl Lisp for StubLisp {
    fn run(&mut self, id: TurnId, _turn: Turn, core: &mut dyn Core) -> Step {
        let plan = self.plans.pop_front().expect("a planned command");
        self.running.insert(id, plan);
        self.step(id, core)
    }

    fn resume(&mut self, id: TurnId, woke: Woke, core: &mut dyn Core) -> Step {
        if woke == Woke::Quit {
            self.running.remove(&id);
            return Step::Done;
        }
        self.step(id, core)
    }
}

/// The core's side: turn ids, claims, parked turns, queued typing, the echo line.
#[derive(Default)]
struct StubCore {
    claims: Claims,
    running: Option<TurnId>,
    next: u64,
    parked: BTreeMap<TurnId, Wait>,
    typed: VecDeque<(BufferId, &'static str)>,
    echo: Option<String>,
}

impl Core for StubCore {
    fn claim(&mut self, buffer: BufferId) -> Result<(), Busy> {
        self.claims
            .claim(buffer, self.running.expect("a running turn"))
    }

    fn message(&mut self, text: &str) {
        self.echo = Some(text.to_owned());
    }
}

impl StubCore {
    fn command(&mut self, lisp: &mut StubLisp) -> TurnId {
        self.next += 1;
        let id = TurnId(self.next);
        self.running = Some(id);
        let step = lisp.run(id, Turn::Command, self);
        self.settle(lisp, id, step);
        id
    }

    fn resume(&mut self, lisp: &mut StubLisp, id: TurnId, woke: Woke) {
        self.parked.remove(&id);
        self.running = Some(id);
        let step = lisp.resume(id, woke, self);
        self.settle(lisp, id, step);
    }

    /// A parked turn keeps its claims; one that ended hands them on, and
    /// the typing queued behind them goes in.
    fn settle(&mut self, lisp: &mut StubLisp, id: TurnId, step: Step) {
        self.running = None;
        if let Step::Waiting(wait) = step {
            self.parked.insert(id, wait);
            return;
        }
        for (buffer, next) in self.claims.release(id) {
            self.resume(lisp, next, Woke::Claimed(buffer));
        }
        self.drain_typing(lisp);
    }

    /// Typing is the core's own edit: straight in when no turn writes the
    /// buffer, queued in key order behind one that does.
    fn type_text(&mut self, lisp: &mut StubLisp, buffer: BufferId, text: &'static str) {
        self.typed.push_back((buffer, text));
        self.drain_typing(lisp);
    }

    fn drain_typing(&mut self, lisp: &mut StubLisp) {
        while let Some(&(buffer, text)) = self.typed.front() {
            if self.claims.holder(buffer).is_some() {
                return;
            }
            lisp.texts.get_mut(&buffer).expect("buffer").insert(text);
            self.typed.pop_front();
        }
    }
}

#[test]
fn a_waiting_command_holds_its_buffer_and_commits_when_it_ends() {
    let mut lisp = StubLisp::default();
    lisp.texts.insert(A, Text::new());
    lisp.plans.push_back(Plan {
        buffer: A,
        before: "x",
        sleeps: true,
        after: "y",
    });
    lisp.plans.push_back(Plan {
        buffer: A,
        before: "z",
        sleeps: false,
        after: "!",
    });
    let mut core = StubCore::default();

    core.type_text(&mut lisp, A, "a");
    assert_eq!(lisp.texts[&A].string(), "a", "typing goes straight in");

    let sleeper = core.command(&mut lisp);
    let before = lisp.texts[&A].buffer.version();
    assert!(
        matches!(core.parked[&sleeper], Wait::Poll { .. }),
        "it parks at its sleep"
    );
    assert_eq!(core.claims.holder(A), Some(sleeper), "holding A");

    let writer = core.command(&mut lisp);
    assert_eq!(
        core.parked[&writer],
        Wait::Buffer(A),
        "a second writer queues on A"
    );
    core.type_text(&mut lisp, A, "b");
    assert_eq!(lisp.texts[&A].string(), "ax", "typing into A queues too");

    core.resume(&mut lisp, sleeper, Woke::Polled(Vec::new()));
    assert!(core.parked.is_empty(), "both commands ended");
    assert_eq!(core.claims.holder(A), None, "and released A");
    assert_eq!(lisp.texts[&A].string(), "axyz!b", "in key order");
    assert!(lisp.texts[&A].buffer.version() > before, "committed");
    assert_eq!(core.echo.as_deref(), Some("!"));
}

#[test]
fn a_quit_ends_a_parked_command_and_frees_its_buffer() {
    let mut lisp = StubLisp::default();
    lisp.texts.insert(A, Text::new());
    lisp.plans.push_back(Plan {
        buffer: A,
        before: "x",
        sleeps: true,
        after: "y",
    });
    let mut core = StubCore::default();

    let sleeper = core.command(&mut lisp);
    core.type_text(&mut lisp, A, "b");
    core.resume(&mut lisp, sleeper, Woke::Quit);
    assert_eq!(core.claims.holder(A), None);
    assert_eq!(
        lisp.texts[&A].string(),
        "xb",
        "its edits so far stay (no rollback)"
    );
}

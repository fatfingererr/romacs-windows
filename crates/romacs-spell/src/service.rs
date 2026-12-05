//! The checking thread: one per process, holding every dictionary it has
//! loaded, so a language switch costs no load and the command loop never
//! waits on one. Requests arrive over a channel; each answer goes to the
//! requester's own receiver, and a check's arrival calls its WAKE.

use crate::check::{misspelled, suggest};
use crate::dict::{Dictionary, Language, script_of};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};

/// Called on the thread once a check's answer is sent.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// A check: SPANS' texts against LANGUAGES.
pub struct Job {
    pub languages: Vec<Language>,
    pub spans: Vec<String>,
}

/// A check's answer: for each span, its misspelled character ranges, and
/// the languages that failed to load, with why.
#[derive(Debug, Default)]
pub struct Checked {
    pub errors: Vec<Vec<Range<usize>>>,
    pub problems: Vec<String>,
}

enum Request {
    Check { job: Job, reply: Sender<Checked>, wake: Option<Wake> },
    Suggest { languages: Vec<Language>, word: String, reply: Sender<Vec<String>> },
    Accept { word: String },
}

/// What the thread holds: its dictionaries, and the words accepted this
/// session, given to each dictionary it loads later.
#[derive(Default)]
struct Worker {
    loaded: HashMap<Language, Result<Dictionary, String>>,
    session: Vec<String>,
}

impl Worker {
    /// LANGUAGES' dictionaries, loading those not loaded, and the problems
    /// of those that failed.
    fn dictionaries(&mut self, languages: &[Language]) -> (Vec<&Dictionary>, Vec<String>) {
        for language in languages {
            if !self.loaded.contains_key(language) {
                let mut loaded = Dictionary::load(language);
                if let Ok(d) = &mut loaded {
                    let script = d.script;
                    self.session.iter().filter(|w| script_of(w) == script).for_each(|w| d.add(w));
                }
                self.loaded.insert(language.clone(), loaded);
            }
        }
        let mut found = Vec::new();
        let mut problems = Vec::new();
        for language in languages {
            match self.loaded.get(language) {
                Some(Ok(d)) => found.push(d),
                Some(Err(e)) => problems.push(e.clone()),
                None => {}
            }
        }
        (found, problems)
    }

    fn serve(&mut self, request: Request) {
        match request {
            Request::Check { job, reply, wake } => {
                let (dicts, problems) = self.dictionaries(&job.languages);
                let errors = job.spans.iter().map(|text| misspelled(&dicts, text)).collect();
                if reply.send(Checked { errors, problems }).is_ok() && let Some(wake) = wake {
                    wake();
                }
            }
            Request::Suggest { languages, word, reply } => {
                let (dicts, _) = self.dictionaries(&languages);
                let _ = reply.send(suggest(&dicts, &word));
            }
            Request::Accept { word } => {
                let script = script_of(&word);
                self.loaded.values_mut().flatten().filter(|d| d.script == script).for_each(|d| d.add(&word));
                self.session.push(word);
            }
        }
    }
}

/// The thread's request channel, started on first use.
fn requests() -> &'static Sender<Request> {
    static REQUESTS: OnceLock<Sender<Request>> = OnceLock::new();
    REQUESTS.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<Request>();
        let spawned = std::thread::Builder::new().name("spell".into()).spawn(move || {
            let mut worker = Worker::default();
            for request in receiver {
                worker.serve(request);
            }
        });
        // A thread that cannot start drops the receiver: every request
        // then finds its answer channel closed, and nothing is flagged.
        drop(spawned);
        sender
    })
}

/// Check JOB on the thread; WAKE, if any, is called once the answer is in
/// the receiver. A closed receiver means the thread is gone.
#[must_use]
pub fn check(job: Job, wake: Option<Wake>) -> Receiver<Checked> {
    let (reply, answer) = mpsc::channel();
    let _ = requests().send(Request::Check { job, reply, wake });
    answer
}

/// Suggestions for WORD from LANGUAGES, computed on the thread.
#[must_use]
pub fn suggestions(languages: Vec<Language>, word: String) -> Receiver<Vec<String>> {
    let (reply, answer) = mpsc::channel();
    let _ = requests().send(Request::Suggest { languages, word, reply });
    answer
}

/// Accept WORD for the rest of the session, in every dictionary of its
/// script, loaded or still to load.
pub fn accept(word: String) {
    let _ = requests().send(Request::Accept { word });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(dir: &std::path::Path) -> Language {
        std::fs::write(dir.join("t.aff"), "SET UTF-8\nSFX S Y 1\nSFX S 0 s .\n").expect("aff");
        std::fs::write(dir.join("t.dic"), "2\nhello\nworld/S\n").expect("dic");
        std::fs::write(dir.join("personal"), "Romacs\n").expect("personal");
        Language { name: "t".into(), aff: dir.join("t.aff"), dic: dir.join("t.dic"), personal: Some(dir.join("personal")) }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("romacs-spell-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn checks_on_the_thread_with_personal_and_session_words() {
        let dir = scratch("thread");
        let language = fixture(&dir);
        let job = |text: &str| Job { languages: vec![language.clone()], spans: vec![text.into()] };
        let answer = check(job("hello Romacs wrld zork"), None).recv().expect("answer");
        assert_eq!(answer.errors, [vec![13..17, 18..22]]);
        accept("zork".into());
        let answer = check(job("zork worlds"), None).recv().expect("answer");
        assert_eq!(answer.errors, [Vec::<Range<usize>>::new()]);
        let first = suggestions(vec![language], "helo".into()).recv().expect("suggestions");
        assert_eq!(first.first().map(String::as_str), Some("hello"));
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn a_missing_language_is_a_problem_not_a_flag() {
        let missing = Language { name: "xx".into(), aff: "/nonexistent/xx.aff".into(), dic: "/nonexistent/xx.dic".into(), personal: None };
        let answer = check(Job { languages: vec![missing], spans: vec!["anything".into()] }, None).recv().expect("answer");
        assert_eq!(answer.errors, [Vec::<Range<usize>>::new()]);
        assert_eq!(answer.problems.len(), 1);
    }
}

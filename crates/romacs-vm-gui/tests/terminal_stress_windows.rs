//! Terminals opened and closed, filled and interrupted, over and over. Run by
//! name, for what it prints and for who watches this process meanwhile: a line
//! `MARK name number` is said where nothing of the last turn should be left.
#![cfg(windows)]
use romacs_vm::{TerminalHost, TerminalPublication};
use romacs_vm_gui::terminal::service::Service;
use std::time::{Duration, Instant};

struct Terminal {
    id: u64,
    text: String,
}

impl Terminal {
    fn open(service: &mut Service, shell: &str, folder: &str) -> Self {
        Self { id: service.create(shell, folder, 100, 30).unwrap(), text: String::new() }
    }

    /// Take what came; whether anything did.
    fn pump(&mut self, service: &mut Service) -> bool {
        let mut came = false;
        service.changed_sessions();
        while let TerminalPublication::Delta(batch) = service.publication(self.id).unwrap() {
            service.published(self.id, batch.revision, true).unwrap();
            came = true;
        }
        if came {
            self.text = service.projected_text(self.id).unwrap();
        }
        came
    }

    fn wait(&mut self, service: &mut Service, what: &str, ready: impl Fn(&str) -> bool) -> Duration {
        let asked = Instant::now();
        while !ready(&self.text) {
            assert!(asked.elapsed() < Duration::from_secs(120), "{what}: {}", &self.text[self.text.ceil_char_boundary(self.text.len().saturating_sub(400))..]);
            if !self.pump(service) {
                let _ = service.ready().recv_timeout(Duration::from_millis(5));
            }
        }
        asked.elapsed()
    }
}

fn prompt(text: &str) -> bool {
    text.trim_end().ends_with('>')
}

/// The middle, the worst tenth and the worst of TIMES, in milliseconds.
fn told(name: &str, mut times: Vec<Duration>) {
    times.sort();
    let at = |part: f64| times[((times.len() - 1) as f64 * part) as usize].as_secs_f64() * 1000.0;
    println!("TIME {name}: {} times, middle {:.1} ms, nine of ten within {:.1} ms, worst {:.1} ms", times.len(), at(0.5), at(0.9), at(1.0));
}

#[test]
#[ignore = "some minutes: a hundred terminals one after another"]
fn a_hundred_one_after_another() {
    let mut service = Service::new();
    let (mut opened, mut closed, mut asked) = (Vec::new(), Vec::new(), Vec::new());
    for n in 0..=100 {
        let begun = Instant::now();
        let mut terminal = Terminal::open(&mut service, "cmd", "c:/");
        asked.push(begun.elapsed());
        terminal.wait(&mut service, "a prompt", prompt);
        opened.push(begun.elapsed());
        service.send(terminal.id, b"echo WO^RKS\r").unwrap();
        terminal.wait(&mut service, "an answer", |text| text.contains("WORKS"));
        let begun = Instant::now();
        service.close(terminal.id).unwrap();
        closed.push(begun.elapsed());
        if n % 10 == 0 {
            // What ends a helper takes two seconds at most.
            std::thread::sleep(Duration::from_millis(2500));
            println!("MARK cycles {n}");
            std::thread::sleep(Duration::from_millis(400));
        }
    }
    told("create returns", asked);
    told("create to prompt", opened);
    told("close returns", closed);
}

#[test]
#[ignore = "measures, and takes a minute"]
fn keys_and_bursts() {
    let folder = tempfile::tempdir().unwrap();
    let line = format!("{}\r\n", "x".repeat(78));
    std::fs::write(folder.path().join("big.txt"), line.repeat(20 * 1024 * 1024 / 80)).unwrap();
    let mut service = Service::new();
    let mut terminal = Terminal::open(&mut service, "cmd", folder.path().to_str().unwrap());
    terminal.wait(&mut service, "a prompt", prompt);
    let mut times = Vec::new();
    for n in 0..200 {
        let key = char::from(b'a' + (n % 26) as u8);
        let count = terminal.text.matches(key).count();
        service.send(terminal.id, &[key as u8]).unwrap();
        times.push(terminal.wait(&mut service, "its echo", |text| text.matches(key).count() > count));
    }
    told("a key to its echo", times);
    service.send(terminal.id, b"\x1b").unwrap();
    service.send(terminal.id, b"cls & type big.txt & echo AL^L\r").unwrap();
    let took = terminal.wait(&mut service, "all of it", |text| text.contains("\nALL"));
    println!("TIME twenty megabytes: {:.1} s, {:.1} MB a second", took.as_secs_f64(), 20.0 / took.as_secs_f64());
    // The editor's turn is never held by it: a key while it runs.
    service.send(terminal.id, b"cls & type big.txt\r").unwrap();
    let mut worst = Duration::ZERO;
    for _ in 0..300 {
        let begun = Instant::now();
        service.send(terminal.id, b" ").unwrap();
        terminal.pump(&mut service);
        worst = worst.max(begun.elapsed());
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("TIME the longest turn under a burst: {:.1} ms", worst.as_secs_f64() * 1000.0);
    let begun = Instant::now();
    service.close(terminal.id).unwrap();
    while std::fs::remove_file(folder.path().join("big.txt")).is_err() || std::fs::remove_dir(folder.path()).is_err() {
        assert!(begun.elapsed() < Duration::from_secs(10), "the shell did not end");
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("TIME a close under a burst to the shell's end: {:.0} ms", begun.elapsed().as_secs_f64() * 1000.0);
    println!("MARK bursts 0");
    std::thread::sleep(Duration::from_secs(3));
    println!("MARK bursts 1");
    std::thread::sleep(Duration::from_millis(400));
}

/// Lines typed as fast as they go, each echoed and each answered: what is
/// written waits for what is read nowhere on the way.
#[test]
#[ignore = "measures, and takes a minute"]
fn much_both_ways() {
    let mut service = Service::new();
    let mut terminal = Terminal::open(&mut service, "cmd", "c:/");
    terminal.wait(&mut service, "a prompt", prompt);
    service.send(terminal.id, b"findstr \"^\"\r").unwrap();
    const LINES: usize = 20_000;
    let line = |n: usize| format!("line-{n:05} {}", "y".repeat(60));
    let begun = Instant::now();
    for first in (1..=LINES).step_by(500) {
        let lines: String = (first..first + 500).map(|n| line(n) + "\r").collect();
        service.send(terminal.id, lines.as_bytes()).unwrap();
        terminal.pump(&mut service);
    }
    // Once as it was typed, once as it was printed; `findstr' keeps the last until it has the next.
    terminal.wait(&mut service, "the last line but one twice", |text| text.matches(&line(LINES - 1)).count() >= 2);
    let took = begun.elapsed().as_secs_f64();
    println!("TIME {LINES} lines both ways: {took:.1} s, {:.2} MB typed", (LINES * line(1).len()) as f64 / 1e6);
    for n in LINES - 2000..LINES {
        assert!(terminal.text.matches(&line(n)).count() >= 2, "line {n} is not there twice");
    }
    service.send(terminal.id, &[3]).unwrap();
    terminal.wait(&mut service, "the prompt again", prompt);
    service.close(terminal.id).unwrap();
}

#[test]
#[ignore = "a minute of six terminals that write, are resized and interrupted"]
fn six_at_once() {
    let mut service = Service::new();
    let mut six: Vec<Terminal> = (0..6).map(|_| Terminal::open(&mut service, "cmd", "c:/")).collect();
    for terminal in &mut six {
        terminal.wait(&mut service, "a prompt", prompt);
    }
    println!("MARK six 0");
    let mut interrupted = Vec::new();
    for round in 0..25 {
        for terminal in &mut six {
            service.send(terminal.id, b"cls & for /l %i in (1,1,1000000) do @echo running-%i\r").unwrap();
        }
        for terminal in &mut six {
            terminal.wait(&mut service, "output", |text| text.contains("\nrunning-"));
        }
        for step in 0..20_u16 {
            for terminal in &mut six {
                service.resize(terminal.id, 80 + step, 20 + step % 7).unwrap();
                terminal.pump(&mut service);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        for terminal in &mut six {
            let begun = Instant::now();
            service.send(terminal.id, &[3]).unwrap();
            terminal.wait(&mut service, "the prompt again", prompt);
            interrupted.push(begun.elapsed());
        }
        if round % 5 == 4 {
            println!("MARK six {}", round + 1);
        }
    }
    told("Ctrl-C to the prompt", interrupted);
    for terminal in six {
        service.close(terminal.id).unwrap();
    }
    std::thread::sleep(Duration::from_millis(2500));
    println!("MARK closed 6");
    std::thread::sleep(Duration::from_millis(400));
}

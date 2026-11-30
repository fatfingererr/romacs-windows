//! A manual timing of the engine on real documents, not a test:
//! `cargo run --release -p romacs-documents --example timing -- FILE.pdf ...`
//!
//! For each file: open, page sizes, 20 pages rendered 1250 px wide through
//! the pool (cold, then the same pages again warm), and one page's text and
//! search.

use std::path::Path;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use romacs_documents::{DocId, Engine, Error, Priority, RenderJob};

const WIDTH: u32 = 1250;
const PAGES: u32 = 20;

fn main() {
    for path in std::env::args().skip(1) {
        if let Err(error) = time_file(Engine::global(), Path::new(&path)) {
            println!("{path}: {error}");
        }
    }
}

fn ms(duration: Duration) -> String {
    format!("{:.1} ms", duration.as_secs_f64() * 1000.0)
}

fn time_file(engine: &Engine, path: &Path) -> Result<(), Error> {
    println!("{}", path.display());
    let start = Instant::now();
    let info = engine.open(path, None)?;
    println!("  open: {} ({} pages)", ms(start.elapsed()), info.pages);
    let start = Instant::now();
    engine.page_sizes(info.id)?;
    println!("  page_sizes: {}", ms(start.elapsed()));
    let first = (info.pages / 3).max(1);
    let pages: Vec<u32> = (first..first + PAGES).filter(|page| *page <= info.pages).collect();
    for pass in ["cold", "warm"] {
        time_renders(engine, info.id, &pages, pass)?;
    }
    time_serial(engine, info.id, &pages[..pages.len().min(5)])?;
    let start = Instant::now();
    let text = engine.text(info.id, first)?;
    println!("  text of page {first}: {} ({} chars)", ms(start.elapsed()), text.len());
    let start = Instant::now();
    let hits = engine.search(info.id, first, "the")?;
    println!("  search \"the\" on page {first}: {} ({} hits)", ms(start.elapsed()), hits.len());
    engine.close(info.id);
    Ok(())
}

/// One page at a time: what a single render costs a worker, warm.
fn time_serial(engine: &Engine, doc: DocId, pages: &[u32]) -> Result<(), Error> {
    let start = Instant::now();
    for &page in pages {
        let (sender, receiver) = channel();
        let job = RenderJob {
            doc,
            page,
            width: WIDTH,
            invert: false,
            priority: Priority::Visible,
        };
        engine.render(job, Box::new(move |result| {
            let _ = sender.send(result.map(drop));
        }));
        receiver.recv().unwrap_or(Err(Error::Dropped))?;
    }
    let count = u32::try_from(pages.len()).unwrap_or(1).max(1);
    println!("  render serial {} pages: {} per page", pages.len(), ms(start.elapsed() / count));
    Ok(())
}

/// Queues every page at once, then waits for all: wall time, and the mean
/// and slowest time from queueing to a page's callback.
fn time_renders(engine: &Engine, doc: DocId, pages: &[u32], pass: &str) -> Result<(), Error> {
    let (sender, receiver) = channel();
    let start = Instant::now();
    for &page in pages {
        let sender = sender.clone();
        let job = RenderJob {
            doc,
            page,
            width: WIDTH,
            invert: false,
            priority: Priority::Visible,
        };
        let begun = Instant::now();
        engine.render(job, Box::new(move |result| {
            let _ = sender.send((begun.elapsed(), result.map(|pixels| pixels.height)));
        }));
    }
    drop(sender);
    let mut latencies = Vec::new();
    for (latency, result) in receiver {
        result?;
        latencies.push(latency);
    }
    let wall = start.elapsed();
    let slowest = latencies.iter().max().copied().unwrap_or_default();
    let count = u32::try_from(latencies.len()).unwrap_or(1).max(1);
    println!(
        "  render {pass} {} pages at {WIDTH} px: wall {}, {} per page, slowest {}",
        latencies.len(),
        ms(wall),
        ms(wall / count),
        ms(slowest)
    );
    Ok(())
}

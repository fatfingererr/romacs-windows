//! The document engine (crates/romacs-documents) as the VM asks it
//! (`romacs-document-query`): each question answered on the engine's
//! threads, the caller waiting. Showing a document is the render thread's
//! (romacs-display-runtime's `render_thread/documents.rs`).
use romacs_display_protocol::document::{DocumentAnswer, DocumentQuery, LinkTarget, PageRect};
use romacs_documents::{DocId, Engine, Target};
use std::path::Path;

/// The process's engine, as the VM's document host.
pub struct Host;

/// Pages a search reads at once, on as many engine threads.
const SEARCH_BATCH: u32 = 16;

impl romacs_vm::DocumentHost for Host {
    fn query(&self, path: &str, password: Option<&str>, query: DocumentQuery) -> Result<DocumentAnswer, String> {
        let engine = Engine::global();
        let info = engine.open(Path::new(path), password).map_err(|e| e.to_string())?;
        answer(engine, info.id, info.pages, info.title, query)
    }
}

fn answer(engine: &Engine, id: DocId, pages: u32, title: Option<String>, query: DocumentQuery) -> Result<DocumentAnswer, String> {
    let text = |e: romacs_documents::Error| e.to_string();
    Ok(match query {
        DocumentQuery::Info => DocumentAnswer::Info { pages, title },
        DocumentQuery::Labels => DocumentAnswer::Labels(engine.labels(id).map_err(text)?),
        DocumentQuery::Outline => DocumentAnswer::Outline(engine.outline(id).map_err(text)?.into_iter().map(|h| (h.level, h.title, h.page)).collect()),
        DocumentQuery::Text { page } => DocumentAnswer::Text(engine.text(id, page).map_err(text)?),
        DocumentQuery::Links { page } => DocumentAnswer::Links(engine.links(id, page).map_err(text)?.into_iter().map(|l| (l.rect, target(l.target))).collect()),
        DocumentQuery::Search { first, last, text: needle } => DocumentAnswer::Hits(search(engine, id, first.max(1)..=last.min(pages), &needle).map_err(text)?),
        DocumentQuery::Select { page, from, to } => {
            let selection = engine.select(id, page, from, to).map_err(text)?;
            DocumentAnswer::Selection { text: selection.text, rects: selection.rects }
        }
        DocumentQuery::Picture { page, width, file } => {
            let (width, height) = picture(engine, id, page, width, &file)?;
            DocumentAnswer::Picture { width, height }
        }
    })
}

pub fn target(target: Target) -> LinkTarget {
    match target {
        Target::Page { page, y } => LinkTarget::Page { page, y },
        Target::Uri(uri) => LinkTarget::Uri(uri),
    }
}

/// Where TEXT is on PAGES, read `SEARCH_BATCH` pages at a time in parallel.
fn search(engine: &Engine, id: DocId, pages: std::ops::RangeInclusive<u32>, text: &str) -> Result<Vec<(u32, PageRect)>, romacs_documents::Error> {
    let pages: Vec<u32> = pages.collect();
    let mut hits = Vec::new();
    for batch in pages.chunks(SEARCH_BATCH as usize) {
        let found: Vec<_> = std::thread::scope(|scope| {
            let jobs: Vec<_> = batch.iter().map(|&page| scope.spawn(move || (page, engine.search(id, page, text)))).collect();
            jobs.into_iter()
                .map(|job| job.join().unwrap_or_else(|_| (0, Err(romacs_documents::Error::MuPdf("search thread panicked".into())))))
                .collect()
        });
        for (page, rects) in found {
            hits.extend(rects?.into_iter().map(|rect| (page, rect)));
        }
    }
    Ok(hits)
}

/// Render PAGE WIDTH pixels wide into the PNG FILE: its size.
fn picture(engine: &Engine, id: DocId, page: u32, width: u32, file: &Path) -> Result<(u32, u32), String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let job = romacs_documents::RenderJob { doc: id, page, width: width.clamp(16, 8192), invert: false, priority: romacs_documents::Priority::Visible };
    let _handle = engine.render(job, Box::new(move |pixels| { let _ = sender.send(pixels); }));
    let pixels = receiver.recv().map_err(|_| "the engine stopped".to_string())?.map_err(|e| e.to_string())?;
    write_png(&pixels, file)?;
    Ok((pixels.width, pixels.height))
}

fn write_png(pixels: &romacs_documents::Pixels, file: &Path) -> Result<(), String> {
    let out = std::fs::File::create(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(out), pixels.width, pixels.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().and_then(|mut writer| writer.write_image_data(&pixels.rgba)).map_err(|e| e.to_string())
}

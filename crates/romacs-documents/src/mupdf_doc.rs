//! Reading a MuPDF document into the engine's types. Everything here runs
//! on the worker thread that owns the document handle.

use mupdf::pdf::PdfDocument;
use mupdf::text_page::TextBlockContent;
use mupdf::{Document, DestinationKind, MetadataName, Outline, Page, TextPage, TextPageFlags};

use crate::geometry::{from_quad, from_rect};
use crate::registry::Source;
use crate::select::Glyph;
use crate::{Error, Heading, Link, Rect, Target, Word};

/// Opens `source`, authenticating with its password when the file is encrypted.
pub(crate) fn open(source: &Source) -> Result<Document, Error> {
    let path = source.path.to_str().ok_or_else(|| {
        Error::MuPdf(format!("not a UTF-8 path: {}", source.path.display()))
    })?;
    let mut doc = Document::open(path)?;
    if doc.needs_password()? {
        let password = source.password.as_deref().ok_or(Error::NeedsPassword)?;
        if !doc.authenticate(password)? {
            return Err(Error::NeedsPassword);
        }
    }
    Ok(doc)
}

/// The page count and the title, if the document names one.
pub(crate) fn summary(doc: &Document) -> Result<(u32, Option<String>), Error> {
    let pages = page_count(doc)?;
    let title = doc
        .metadata(MetadataName::Title)
        .ok()
        .filter(|title| !title.trim().is_empty());
    Ok((pages, title))
}

fn page_count(doc: &Document) -> Result<u32, Error> {
    Ok(u32::try_from(doc.page_count()?).unwrap_or(0))
}

/// The 0-based index of page `page` (from 1), checked against the count.
pub(crate) fn page_index(page: u32, pages: u32) -> Result<i32, Error> {
    let out_of_range = Error::PageOutOfRange { page, pages };
    if page == 0 || page > pages {
        return Err(out_of_range);
    }
    i32::try_from(page - 1).map_err(|_| out_of_range)
}

pub(crate) fn load_page(doc: &Document, page: u32) -> Result<Page, Error> {
    Ok(doc.load_page(page_index(page, page_count(doc)?)?)?)
}

pub(crate) fn page_sizes(doc: &Document) -> Result<Vec<(f32, f32)>, Error> {
    (1..=page_count(doc)?)
        .map(|page| {
            let bounds = load_page(doc, page)?.bounds()?;
            Ok((bounds.width(), bounds.height()))
        })
        .collect()
}

/// Every page's label, or all `None` when the document defines none.
pub(crate) fn labels(doc: &Document) -> Result<Vec<Option<String>>, Error> {
    let pages = usize::try_from(page_count(doc)?).unwrap_or(0);
    let Some(pdf) = labelled_pdf(doc)? else {
        return Ok(vec![None; pages]);
    };
    (0..pages)
        .map(|index| Ok(Some(pdf.page_label(index)?).filter(|label| !label.is_empty())))
        .collect()
}

fn labelled_pdf(doc: &Document) -> Result<Option<PdfDocument>, Error> {
    let Ok(pdf) = PdfDocument::try_from(doc.clone()) else {
        return Ok(None);
    };
    let has_labels = pdf.catalog()?.get_dict("PageLabels")?.is_some();
    Ok(has_labels.then_some(pdf))
}

fn text_page(page: &Page) -> Result<TextPage, Error> {
    Ok(page.to_text_page(TextPageFlags::empty())?)
}

pub(crate) fn text(page: &Page) -> Result<String, Error> {
    Ok(text_page(page)?.to_text()?)
}

pub(crate) fn words(page: &Page) -> Result<Vec<Word>, Error> {
    let words = text_page(page)?.words();
    Ok(words
        .into_iter()
        .map(|word| Word {
            text: word.text,
            rect: from_rect(word.bounds),
        })
        .collect())
}

/// Every hit of `needle`, ignoring case: one box per line a hit covers.
pub(crate) fn search(page: &Page, needle: &str) -> Result<Vec<Rect>, Error> {
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let quads = text_page(page)?.search(needle)?;
    Ok(quads.iter().map(from_quad).collect())
}

/// The page's characters in reading order, each tagged with its line.
pub(crate) fn glyphs(page: &Page) -> Result<Vec<Glyph>, Error> {
    let structured = text_page(page)?.structured();
    let lines = structured
        .blocks
        .into_iter()
        .filter_map(|block| match block.content {
            TextBlockContent::Text { lines } => Some(lines),
            _ => None,
        })
        .flatten();
    Ok(lines
        .enumerate()
        .flat_map(|(line, text)| {
            text.chars.into_iter().map(move |ch| Glyph {
                ch: ch.ch,
                rect: from_quad(&ch.quad),
                line,
            })
        })
        .collect())
}

pub(crate) fn links(page: &Page) -> Result<Vec<Link>, Error> {
    Ok(page
        .links()?
        .filter_map(|link| {
            let target = target(&link)?;
            Some(Link {
                rect: from_rect(link.bounds),
                target,
            })
        })
        .collect())
}

fn target(link: &mupdf::Link) -> Option<Target> {
    match &link.dest {
        Some(dest) => Some(Target::Page {
            page: dest.loc.page_number + 1,
            y: destination_y(dest.kind),
        }),
        None if !link.uri.is_empty() => Some(Target::Uri(link.uri.clone())),
        None => None,
    }
}

/// The y a destination scrolls to, in fitz page space (top-left origin).
fn destination_y(kind: DestinationKind) -> Option<f32> {
    match kind {
        DestinationKind::XYZ { top, .. }
        | DestinationKind::FitH { top }
        | DestinationKind::FitBH { top } => top,
        DestinationKind::FitR { top, bottom, .. } => Some(top.min(bottom)),
        _ => None,
    }
}

pub(crate) fn outline(doc: &Document) -> Result<Vec<Heading>, Error> {
    let mut headings = Vec::new();
    flatten(&doc.outlines()?, 1, &mut headings);
    Ok(headings)
}

fn flatten(entries: &[Outline], level: u32, into: &mut Vec<Heading>) {
    for entry in entries {
        into.push(Heading {
            level,
            title: entry.title.clone(),
            page: entry.dest.map(|dest| dest.loc.page_number + 1),
        });
        flatten(&entry.down, level + 1, into);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_index_counts_from_one_and_checks_the_range() {
        assert_eq!(page_index(1, 3), Ok(0));
        assert_eq!(page_index(3, 3), Ok(2));
        assert_eq!(page_index(0, 3), Err(Error::PageOutOfRange { page: 0, pages: 3 }));
        assert_eq!(page_index(4, 3), Err(Error::PageOutOfRange { page: 4, pages: 3 }));
    }
}

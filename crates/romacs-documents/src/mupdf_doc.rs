//! Reading a `MuPDF` document into the engine's types. Everything here runs
//! on the worker thread that owns the document handle.

use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::text_page::{SearchHitResponse, TextBlockContent};
use mupdf::{Document, DestinationKind, MetadataName, Outline, Page, TextPage, TextPageFlags};

use crate::geometry::{from_quad, from_rect};
use crate::registry::Source;
use crate::select::Glyph;
use crate::{Error, Heading, Link, Rect, Target, Word};

/// Opens `source`, authenticating with its password when the file is
/// encrypted. A PDF's handle looks pages up through the page tree: `MuPDF`'s
/// default maps every page on the first lookup, reading every page object,
/// which in a large book scattered over a cold disk takes a minute.
pub(crate) fn open(source: &Source) -> Result<Document, Error> {
    let path = source.path.to_str().ok_or_else(|| {
        Error::MuPdf(format!("not a UTF-8 path: {}", source.path.display()))
    })?;
    let mut doc = Document::open(path)?;
    if let Ok(mut pdf) = PdfDocument::try_from(doc.clone()) {
        pdf.set_page_tree_cache(false);
    }
    if doc.needs_password()? {
        let password = source.password.as_deref().ok_or(Error::NeedsPassword)?;
        if !doc.authenticate(password)? {
            return Err(Error::NeedsPassword);
        }
    }
    Ok(doc)
}

/// What an open learns of a document.
pub(crate) struct Summary {
    pub(crate) pages: u32,
    pub(crate) title: Option<String>,
    pub(crate) first_page: (f32, f32),
}

/// The page count, the title if the document names one, and page 1's size,
/// which reads only the page tree's first branch.
pub(crate) fn summary(doc: &Document) -> Result<Summary, Error> {
    let pages = page_count(doc)?;
    let title = doc
        .metadata(MetadataName::Title)
        .ok()
        .filter(|title| !title.trim().is_empty());
    let first_page = if pages == 0 { LETTER_SIZE } else { page_size(doc, 1)? };
    Ok(Summary { pages, title, first_page })
}

/// Page `page`'s (width, height) in points, read as `page_sizes` reads it.
fn page_size(doc: &Document, page: u32) -> Result<(f32, f32), Error> {
    match PdfDocument::try_from(doc.clone()) {
        Ok(pdf) => pdf_page_size(&pdf, page - 1),
        Err(_) => loaded_page_size(doc, page),
    }
}

/// `doc` as a PDF whose page tree is mapped, for work that looks up every
/// page: one walk instead of one from the root per page. Mapping fixes a
/// page count the tree does not bear out, so count the pages after it.
fn mapped_pdf(doc: &Document) -> Result<Option<PdfDocument>, Error> {
    let Ok(mut pdf) = PdfDocument::try_from(doc.clone()) else {
        return Ok(None);
    };
    pdf.set_page_tree_cache(true);
    if page_count(doc)? > 0 {
        pdf.find_page(0)?;
    }
    Ok(Some(pdf))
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

/// Every page's (width, height) in points. A PDF's come from its page
/// tree (boxes, rotation, user unit) without loading any page: loading
/// thousands of pages takes seconds.
pub(crate) fn page_sizes(doc: &Document) -> Result<Vec<(f32, f32)>, Error> {
    match mapped_pdf(doc)? {
        Some(pdf) => (0..page_count(doc)?).map(|index| pdf_page_size(&pdf, index)).collect(),
        None => (1..=page_count(doc)?).map(|page| loaded_page_size(doc, page)).collect(),
    }
}

fn loaded_page_size(doc: &Document, page: u32) -> Result<(f32, f32), Error> {
    let bounds = load_page(doc, page)?.bounds()?;
    Ok((bounds.width(), bounds.height()))
}

fn pdf_page_size(pdf: &PdfDocument, index: u32) -> Result<(f32, f32), Error> {
    let page = pdf.find_page(i32::try_from(index).unwrap_or(i32::MAX))?;
    let media = page_box(&page, "MediaBox")?.unwrap_or(LETTER);
    let crop = page_box(&page, "CropBox")?.map_or(media, |crop| intersect(crop, media));
    let rotate = match page.get_dict_inheritable("Rotate")? {
        Some(rotate) => rotate.as_int()?,
        None => 0,
    };
    let unit = match page.get_dict("UserUnit")? {
        Some(unit) => unit.as_float()?,
        None => 1.0,
    };
    Ok(rotated_size(crop, rotate, unit))
}

/// The default page when a PDF names no media box: US Letter.
const LETTER: Rect = [0.0, 0.0, 612.0, 792.0];
const LETTER_SIZE: (f32, f32) = (612.0, 792.0);

/// A page box, normalised so x0 <= x1 and y0 <= y1.
fn page_box(page: &PdfObject, key: &str) -> Result<Option<Rect>, Error> {
    let Some(array) = page.get_dict_inheritable(key)? else {
        return Ok(None);
    };
    let mut corners = [0.0_f32; 4];
    for (index, corner) in (0..4).zip(&mut corners) {
        let Some(value) = array.get_array(index)? else {
            return Ok(None);
        };
        *corner = value.as_float()?;
    }
    let [x0, y0, x1, y1] = corners;
    Ok(Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]))
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let rect = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    if rect[0] < rect[2] && rect[1] < rect[3] { rect } else { b }
}

/// The displayed size of a page box turned `rotate` degrees, in points.
pub(crate) fn rotated_size(rect: Rect, rotate: i32, unit: f32) -> (f32, f32) {
    let unit = if unit.is_finite() && unit > 0.0 { unit } else { 1.0 };
    let (w, h) = ((rect[2] - rect[0]) * unit, (rect[3] - rect[1]) * unit);
    if rotate.rem_euclid(180) == 90 { (h, w) } else { (w, h) }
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
            line: (word.block, word.line),
        })
        .collect())
}

/// Every hit of `needle`, ignoring case: each its boxes, one per line it covers.
pub(crate) fn search(page: &Page, needle: &str) -> Result<Vec<Vec<Rect>>, Error> {
    let mut hits = Vec::new();
    if needle.is_empty() {
        return Ok(hits);
    }
    text_page(page)?.search_cb(needle, &mut hits, |hits: &mut Vec<Vec<Rect>>, quads| {
        hits.push(quads.iter().map(from_quad).collect());
        SearchHitResponse::ContinueSearch
    })?;
    Ok(hits)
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
    fn rotation_swaps_the_sides_and_the_unit_scales_them() {
        let rect = [0.0, 0.0, 300.0, 400.0];
        assert_eq!(rotated_size(rect, 0, 1.0), (300.0, 400.0));
        assert_eq!(rotated_size(rect, 90, 1.0), (400.0, 300.0));
        assert_eq!(rotated_size(rect, -270, 2.0), (800.0, 600.0));
        assert_eq!(rotated_size(rect, 180, f32::NAN), (300.0, 400.0));
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "small exact values")]
    fn crop_boxes_clip_to_the_media_box() {
        let media = [0.0, 0.0, 612.0, 792.0];
        assert_eq!(intersect([10.0, 10.0, 700.0, 500.0], media), [10.0, 10.0, 612.0, 500.0]);
        assert_eq!(intersect([700.0, 0.0, 800.0, 10.0], media), media);
    }

    #[test]
    fn page_index_counts_from_one_and_checks_the_range() {
        assert_eq!(page_index(1, 3), Ok(0));
        assert_eq!(page_index(3, 3), Ok(2));
        assert_eq!(page_index(0, 3), Err(Error::PageOutOfRange { page: 0, pages: 3 }));
        assert_eq!(page_index(4, 3), Err(Error::PageOutOfRange { page: 4, pages: 3 }));
    }
}

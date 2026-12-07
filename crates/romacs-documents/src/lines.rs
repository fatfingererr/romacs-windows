//! Words to labels: the words inside an area, and runs of them on one line
//! joined, as an atlas's labels read. Pure.

use crate::geometry::union;
use crate::{Rect, Word};

/// The words whose box's centre lies in `area`; all of them with no area.
#[must_use]
pub fn within(words: Vec<Word>, area: Option<Rect>) -> Vec<Word> {
    let Some(area) = area else { return words };
    words
        .into_iter()
        .filter(|word| {
            let [left, top, right, bottom] = word.rect;
            let centre = (f32::midpoint(left, right), f32::midpoint(top, bottom));
            (area[0]..=area[2]).contains(&centre.0) && (area[1]..=area[3]).contains(&centre.1)
        })
        .collect()
}

/// `words`, in reading order, joined into lines: a word joins the one
/// before it when `MuPDF` read them on one line, which holds a label
/// however it is turned, or when they share most of a line's height and
/// the gap between them is under a line's height.
#[must_use]
pub fn lines(words: &[Word]) -> Vec<Word> {
    let mut lines: Vec<Word> = Vec::new();
    for word in words {
        match lines.last_mut() {
            Some(line) if line.line == word.line || continues(line.rect, word.rect) => {
                line.text.push(' ');
                line.text.push_str(&word.text);
                line.rect = union(line.rect, word.rect);
                line.line = word.line;
            }
            _ => lines.push(word.clone()),
        }
    }
    lines
}

/// Whether a word at `next` goes on the line at `line`.
fn continues(line: Rect, next: Rect) -> bool {
    let height = (line[3] - line[1]).min(next[3] - next[1]).max(f32::EPSILON);
    let shared = line[3].min(next[3]) - line[1].max(next[1]);
    let gap = next[0] - line[2];
    shared >= height / 2.0 && (-height..height).contains(&gap)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A word 60 points wide and 10 high at (`x`, `y`), on a line of its own.
    fn word(text: &str, x: f32, y: f32) -> Word {
        let line = (0, usize::from(text.as_bytes()[0]));
        Word { text: text.to_owned(), rect: [x, y, x + 60.0, y + 10.0], line }
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "unions of exact small values")]
    fn neighbours_on_a_line_join_and_far_ones_do_not() {
        let words = [word("Radial", 0.0, 0.0), word("artery", 64.0, 1.0), word("Ulna", 300.0, 0.0),
                     word("Median", 0.0, 40.0), word("nerve", 64.0, 40.0)];
        let joined = lines(&words);
        let texts: Vec<&str> = joined.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["Radial artery", "Ulna", "Median nerve"]);
        assert_eq!(joined[0].rect, [0.0, 0.0, 124.0, 11.0]);
        assert_eq!(joined[2].rect, [0.0, 40.0, 124.0, 50.0]);
    }

    #[test]
    fn an_area_keeps_the_words_centred_in_it() {
        let words = vec![word("in", 10.0, 10.0), word("out", 200.0, 10.0)];
        let kept = within(words.clone(), Some([0.0, 0.0, 100.0, 100.0]));
        assert_eq!(kept, [words[0].clone()]);
        assert_eq!(within(words.clone(), None), words);
    }
}

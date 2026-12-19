//! Replacing a file whole (Windows's `ReplaceFileW`): what a replacement that
//! was tried left, and what to do of it, decided in memory.
use std::io;

/// What stands at one of a replacement's names after it, by the identities
/// read before; `Other` is another file, or one that cannot be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    Missing,
    Old,
    New,
    Other,
}

/// What is done once a replacement was tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// The new file has the name, the old one the backup's: done.
    Replaced,
    /// Nothing moved: the old file has its name, the new one its own.
    Unchanged,
    /// The name is empty, the old file at the backup's: back, replacing nothing.
    PutBack,
    /// Anything else: nothing touched, and where each is said.
    Stuck,
}

/// What to do after a replacement, from what was FOUND at the file's name,
/// the backup's and the new file's, in that order. Only the one undoing that
/// is sure is made (`Recovery::PutBack`); no file is deleted to tidy up.
// HOST(pure): decides in memory, from what was seen
#[must_use]
pub fn recovery(found: [Found; 3]) -> Recovery {
    use Found::{Missing, New, Old};
    match found {
        [New, Old, Missing] => Recovery::Replaced,
        [Old, _, New] => Recovery::Unchanged,
        [Missing, Old, New | Missing] => Recovery::PutBack,
        _ => Recovery::Stuck,
    }
}

/// What a replacement that failed left at FILE's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// The old file, as before; nothing changed for good.
    Unchanged,
    /// The new text, with something after it gone wrong.
    Replaced,
    /// Neither, or not known: the old file may be at the backup's name.
    Elsewhere,
}

/// A replacement that failed: what it LEFT, and why.
#[derive(Debug)]
pub struct Failed {
    pub left: Left,
    pub error: io::Error,
}

#[cfg(test)]
mod tests {
    use super::{Found, Recovery, recovery};

    /// After a replacement only the old file at the backup's name, with its
    /// own name empty, is moved; everything else is left as it stands.
    #[test]
    fn a_failed_replacement_is_undone_only_where_that_is_sure() {
        use Found::{Missing, New, Old, Other};
        assert_eq!(recovery([New, Old, Missing]), Recovery::Replaced);
        // 1175, 1176 with a backup name, a file in use: nothing moved.
        assert_eq!(recovery([Old, Missing, New]), Recovery::Unchanged);
        assert_eq!(recovery([Old, Other, New]), Recovery::Unchanged);
        // 1177: the old file under the backup's name, the new one where it was.
        assert_eq!(recovery([Missing, Old, New]), Recovery::PutBack);
        assert_eq!(recovery([Missing, Old, Missing]), Recovery::PutBack);
        // Another file at the name, or the old one gone: touch nothing.
        for found in [[Other, Old, New], [Missing, Missing, New], [Missing, Other, New], [New, Missing, Missing], [New, Other, Missing],
                      [Old, Old, Missing], [Missing, Missing, Missing], [Other, Other, Other]] {
            assert_eq!(recovery(found), Recovery::Stuck, "{found:?}");
        }
    }
}

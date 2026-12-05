//! Message flags as one small bitset, with their Maildir letters and IMAP names.

/// A set of message flags.  Maildir letters `D F P R S T`, IMAP `\Draft \Flagged
/// $Forwarded \Answered \Seen \Deleted`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Flags(u8);

const TABLE: [(u8, char, &str); 6] = [
    (1, 'D', "\\Draft"),
    (2, 'F', "\\Flagged"),
    (4, 'P', "$Forwarded"),
    (8, 'R', "\\Answered"),
    (16, 'S', "\\Seen"),
    (32, 'T', "\\Deleted"),
];

impl Flags {
    pub const EMPTY: Self = Self(0);
    pub const DRAFT: Self = Self(1);
    pub const FLAGGED: Self = Self(2);
    pub const ANSWERED: Self = Self(8);
    pub const SEEN: Self = Self(16);

    /// Flags kept the same on both sides in `two-way` mode.  `T` (`\Deleted`) is
    /// left out on purpose: sync never deletes on the server, and Gmail
    /// expunges a message flagged `\Deleted`.
    pub const TWO_WAY: Self = Self(2 | 8 | 16);

    /// Flags a download takes from the server.
    pub const PULLED: Self = Self(1 | 2 | 8 | 16);

    /// Parse Maildir info letters (`"FS"`); unknown letters are ignored.
    #[must_use]
    pub fn from_letters(letters: &str) -> Self {
        let mut bits = 0;
        for c in letters.chars() {
            if let Some((bit, _, _)) = TABLE.iter().find(|(_, l, _)| *l == c) {
                bits |= bit;
            }
        }
        Self(bits)
    }

    /// Maildir info letters, in ASCII order.
    #[must_use]
    pub fn letters(self) -> String {
        TABLE
            .iter()
            .filter(|(bit, _, _)| self.0 & bit != 0)
            .map(|(_, l, _)| *l)
            .collect()
    }

    /// Parse IMAP flag names (system flags case-insensitively); keywords other
    /// than `$Forwarded` are ignored.
    #[must_use]
    pub fn from_imap<S: AsRef<str>>(names: &[S]) -> Self {
        let mut bits = 0;
        for name in names {
            let name = name.as_ref();
            if let Some((bit, _, _)) = TABLE.iter().find(|(_, _, n)| n.eq_ignore_ascii_case(name)) {
                bits |= bit;
            }
        }
        Self(bits)
    }

    /// IMAP flag names of this set.
    #[must_use]
    pub fn imap_names(self) -> Vec<&'static str> {
        TABLE
            .iter()
            .filter(|(bit, _, _)| self.0 & bit != 0)
            .map(|(_, _, n)| *n)
            .collect()
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn intersect(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    #[must_use]
    pub const fn minus(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_round_trip_in_maildir_order() {
        let f = Flags::from_letters("TSRFPD");
        assert_eq!(f.letters(), "DFPRST");
        assert_eq!(Flags::from_letters("Sx,").letters(), "S");
    }

    #[test]
    fn imap_names_map_to_letters() {
        let f = Flags::from_imap(&["\\seen", "\\Flagged", "$Forwarded", "\\Recent", "$Junk"]);
        assert_eq!(f.letters(), "FPS");
        assert_eq!(
            Flags::from_letters("RS").imap_names(),
            vec!["\\Answered", "\\Seen"]
        );
    }

    #[test]
    fn two_way_leaves_out_deleted_and_draft() {
        assert_eq!(Flags::TWO_WAY.letters(), "FRS");
        assert!(!Flags::TWO_WAY.contains(Flags::from_letters("T")));
    }
}

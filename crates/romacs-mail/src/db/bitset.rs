//! A fixed-width set of message or thread ids, one bit each.

/// Ids `0..len` as bits; ids past `len` are never members.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bitset {
    words: Vec<u64>,
}

impl Bitset {
    /// The empty set over ids `0..len`.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self { words: vec![0; len.div_ceil(64)] }
    }

    /// Whether `id` is a member.
    #[must_use]
    pub fn contains(&self, id: usize) -> bool {
        self.words.get(id >> 6).is_some_and(|w| w & (1 << (id & 63)) != 0)
    }

    /// Add `id`, growing the set when it lies past the end.
    pub fn insert(&mut self, id: usize) {
        if id >> 6 >= self.words.len() {
            self.words.resize((id >> 6) + 1, 0);
        }
        self.words[id >> 6] |= 1 << (id & 63);
    }

    /// Remove `id`.
    pub fn remove(&mut self, id: usize) {
        if let Some(w) = self.words.get_mut(id >> 6) {
            *w &= !(1 << (id & 63));
        }
    }

    /// Keep only the members of `other` too.
    pub fn and(&mut self, other: &Self) {
        for (i, w) in self.words.iter_mut().enumerate() {
            *w &= other.words.get(i).copied().unwrap_or(0);
        }
    }

    /// Add every member of `other`.
    pub fn or(&mut self, other: &Self) {
        if other.words.len() > self.words.len() {
            self.words.resize(other.words.len(), 0);
        }
        for (w, o) in self.words.iter_mut().zip(&other.words) {
            *w |= o;
        }
    }

    /// Remove every member of `other`.
    pub fn and_not(&mut self, other: &Self) {
        for (w, o) in self.words.iter_mut().zip(&other.words) {
            *w &= !o;
        }
    }

    /// How many members.
    #[must_use]
    pub fn count(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    /// The members, ascending.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(i, &word)| {
            let mut w = word;
            std::iter::from_fn(move || {
                (w != 0).then(|| {
                    let bit = w.trailing_zeros() as usize;
                    w &= w - 1;
                    (i << 6) + bit
                })
            })
        })
    }
}

impl FromIterator<usize> for Bitset {
    fn from_iter<I: IntoIterator<Item = usize>>(iter: I) -> Self {
        let mut set = Self::default();
        for id in iter {
            set.insert(id);
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::Bitset;

    #[test]
    fn set_algebra() {
        let mut a: Bitset = [1, 64, 130].into_iter().collect();
        let b: Bitset = [64, 130, 500].into_iter().collect();
        assert!(a.contains(64) && !a.contains(65) && !a.contains(10_000));
        let mut both = a.clone();
        both.and(&b);
        assert_eq!(both.iter().collect::<Vec<_>>(), [64, 130]);
        let mut either = a.clone();
        either.or(&b);
        assert_eq!(either.count(), 4);
        a.and_not(&b);
        assert_eq!(a.iter().collect::<Vec<_>>(), [1]);
        a.remove(1);
        assert_eq!(a.count(), 0);
    }
}

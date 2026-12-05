//! Reading message files: a file's head, and many files at once, as a
//! cold page cache waits on the disk once per file.

use std::io::Read;

/// Threads reading files at once.
const READERS: usize = 16;

/// The first `max` bytes of the file at `path`; empty when it cannot be read.
#[must_use]
pub fn head(path: &str, max: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(4096);
    if path.is_empty() || std::fs::File::open(path).and_then(|f| f.take(max).read_to_end(&mut out)).is_err() {
        out.clear();
    }
    out
}

/// `f` over `items` on up to `READERS` threads, results in order.
pub fn par_map<T: Sync, R: Send + Default + Clone>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let per = items.len().div_ceil(READERS).max(1);
    std::thread::scope(|scope| {
        let chunks: Vec<_> = items
            .chunks(per)
            .map(|chunk| (chunk.len(), scope.spawn(|| chunk.iter().map(&f).collect::<Vec<R>>())))
            .collect();
        chunks
            .into_iter()
            .flat_map(|(len, h)| h.join().unwrap_or_else(|_| vec![R::default(); len]))
            .collect()
    })
}

//! Immutable cons graphs (v1) and UTF-8 string graphs (v2).
//! Indices are typed, never process pointers. Authenticated regions precede access.
use super::*;
use sha2::{Digest, Sha256};
use std::{fs::File, path::Path, sync::Arc};
const PAGE: usize = 4096;
const MANIFEST: &[u8; 8] = b"VM2PAGE1";
struct PageIntegrity {
    hashes: Vec<[u8; 32]>,
    verified: Vec<std::sync::atomic::AtomicBool>,
}
pub(super) const IMAGE: usize = 1 << 60;
const MAGIC: &[u8; 8] = b"VM2IMG03";
const LEGACY_MAGIC: &[u8; 8] = b"VM2IMG02";
fn content_key(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut key = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(key, "{byte:02x}").unwrap();
    }
    key
}
/// The bytes of an image: a store entry mapped read-only and copy-on-write,
/// or bytes the caller handed over (`from_bytes`).
enum Bytes {
    Mapped(memmap2::Mmap),
    Owned(Box<[u8]>),
}
impl std::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Bytes::Mapped(map) => map,
            Bytes::Owned(bytes) => bytes,
        }
    }
}
pub struct ImageRegion {
    data: Bytes,
    offset: usize,
    legacy_fixnums: bool,
    len: usize,
    strings: usize,
    blob: usize,
    integrity: Option<PageIntegrity>,
    pub(super) symbol_slots: std::sync::atomic::AtomicUsize,
}
impl ImageRegion {
    /// An image from BYTES, validated whole before it is returned: every
    /// edge and string is checked, as no page manifest vouches for them.
    ///
    /// # Errors
    /// A malformed header, record, string or edge.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Arc<Self>> {
        Self::new(Bytes::Owned(bytes.into_boxed_slice()), None)
    }
    fn new(data: Bytes, integrity: Option<PageIntegrity>) -> Result<Arc<Self>> {
        if !cfg!(target_endian = "little") {
            return Err("image ABI requires little endian".into());
        }
        let bytes = data.len();
        if bytes == 0 || bytes > isize::MAX as usize {
            return Err("empty or oversized image".into());
        }
        let mut image = Self {
            data,
            offset: 0,
            legacy_fixnums: true,
            len: bytes / 16,
            strings: 0,
            blob: bytes,
            integrity,
            symbol_slots: std::sync::atomic::AtomicUsize::new(0),
        };
        let result: Result<()> = (|| {
            image.verify(0, bytes.min(64))?;
            let data = image.data();
            if data.starts_with(MAGIC) || data.starts_with(LEGACY_MAGIC) {
                let legacy_fixnums = data.starts_with(LEGACY_MAGIC);
                if bytes < 64 {
                    return Err("truncated v2 image header".into());
                }
                let word = |at| {
                    usize::try_from(u64::from_le_bytes(data[at..at + 8].try_into().unwrap()))
                        .map_err(|_| "image size overflow")
                };
                let conses = word(8)?;
                let strings = word(16)?;
                let blob_bytes = word(24)?;
                let blob = conses
                    .checked_add(strings)
                    .and_then(|n| n.checked_mul(16))
                    .and_then(|n| n.checked_add(64))
                    .ok_or("image size overflow")?;
                if conses >= IMAGE
                    || strings >= IMAGE
                    || blob.checked_add(blob_bytes) != Some(bytes)
                {
                    return Err("invalid v2 image lengths".into());
                }
                image.legacy_fixnums = legacy_fixnums;
                image.offset = 64;
                image.len = conses;
                image.strings = strings;
                image.blob = blob;
            } else if !bytes.is_multiple_of(16) {
                return Err("image must contain complete cons records".into());
            }
            if image.integrity.is_some() {
                return Ok(());
            }
            for i in 0..image.strings {
                image.string(i)?;
            }
            for i in 0..image.len {
                let pair = image.pair(i)?;
                for v in [pair.0, pair.1] {
                    match v.tag() {
                        1 => (),
                        0 if v == Value::NIL => (),
                        2 if v == Value::TRUE => (),
                        3 if Vm::image_value(v) => {
                            if ((v.payload() as usize) & !IMAGE) >= image.len {
                                return Err("image cons index out of range".into());
                            }
                        }
                        0 if Vm::image_value(v) => {
                            if ((v.payload() as usize) & !IMAGE) >= image.strings {
                                return Err("image string index out of range".into());
                            }
                        }
                        _ => {
                            return Err(
                                "image edge is not an immutable image object or immediate".into()
                            );
                        }
                    }
                }
            }
            Ok(())
        })();
        result?;
        Ok(Arc::new(image))
    }
    fn data(&self) -> &[u8] {
        &self.data
    }
    /// Content lookup is exact and fails closed; it never boots from source.
    /// Pages are mapped, not read: each is checked against the manifest's
    /// hash the first time it is accessed.
    ///
    /// # Errors
    /// A malformed key, a missing or tampered entry or manifest, a length
    /// the manifest does not vouch for, or a header that fails validation.
    pub fn open(store: &Path, key: &str) -> Result<Arc<Self>> {
        if key.len() != 64
            || !key
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("image key must be 64 lowercase hexadecimal digits".into());
        }
        let manifest =
            // TODO(#436): the code-image store read by path, unpaired, until the shared-read slice
            // HOST(std::fs, block): the code-image store, reached only through the vm2 adapter's --image,
            // --code-image and --cache-store; world builds refuse images (M1); a read by path, which
            // a FIFO there would block
            std::fs::read(store.join(format!("{key}.pages"))).map_err(|e| e.to_string())?;
        let header = manifest
            .split_first_chunk::<8>()
            .and_then(|(magic, rest)| Some((magic, rest.split_first_chunk::<8>()?)));
        let Some((magic, (size, hashes))) = header else {
            return Err("image page manifest hash mismatch".into());
        };
        if content_key(&manifest) != key || magic != MANIFEST {
            return Err("image page manifest hash mismatch".into());
        }
        let bytes = usize::try_from(u64::from_le_bytes(*size)).map_err(|_| "image size overflow")?;
        let pages = bytes.div_ceil(PAGE);
        let (hashes, partial) = hashes.as_chunks::<32>();
        if bytes == 0 || hashes.len() != pages || !partial.is_empty() {
            return Err("invalid page manifest length".into());
        }
        // TODO(#436): the code-image store opened by path, unpaired, until the shared-read slice
        // HOST(File::open, block): the code-image store, reached only through the vm2 adapter's --image,
        // --code-image and --cache-store; world builds refuse images (M1); an open by path, which
        // a FIFO there would block
        let file = File::open(store.join(key)).map_err(|e| e.to_string())?;
        // HOST(metadata, pure): the code-image store, reached only through the vm2 adapter's --image,
        // --code-image and --cache-store; world builds refuse images (M1)
        if file.metadata().map_err(|e| e.to_string())?.len() != bytes as u64 {
            return Err("image length differs from authenticated manifest".into());
        }
        let integrity = PageIntegrity {
            hashes: hashes.to_vec(),
            verified: (0..pages)
                .map(|_| std::sync::atomic::AtomicBool::new(false))
                .collect(),
        };
        let map = map_entry(&file)?;
        map.advise(memmap2::Advice::Random).map_err(|e| e.to_string())?;
        Self::new(Bytes::Mapped(map), Some(integrity))
    }
    fn verify(&self, start: usize, end: usize) -> Result<()> {
        use std::sync::atomic::Ordering;
        if start > end || end > self.data.len() {
            return Err("image access outside mapping".into());
        }
        if let Some(integrity) = &self.integrity {
            if start == end {
                return Ok(());
            }
            for page in start / PAGE..=(end - 1) / PAGE {
                if !integrity.verified[page].load(Ordering::Acquire) {
                    let bytes = &self.data()[page * PAGE..self.data.len().min((page + 1) * PAGE)];
                    let actual: [u8; 32] = Sha256::digest(bytes).into();
                    if actual != integrity.hashes[page] {
                        return Err(format!("image page {page} hash mismatch"));
                    }
                    integrity.verified[page].store(true, Ordering::Release);
                }
            }
        }
        Ok(())
    }
    fn validate_edge(&self, v: Value) -> Result<()> {
        match v.tag() {
            7 if v != Value::UNBOUND
                && v.payload() as usize
                    <= self.symbol_slots.load(std::sync::atomic::Ordering::Acquire) =>
            {
                Ok(())
            }
            1 => Ok(()),
            0 if v == Value::NIL => Ok(()),
            2 if v == Value::TRUE => Ok(()),
            3 if Vm::image_value(v) && ((v.payload() as usize) & !IMAGE) < self.len => Ok(()),
            0 if Vm::image_value(v) && ((v.payload() as usize) & !IMAGE) < self.strings => Ok(()),
            _ => Err("image edge is not a valid immutable object or immediate".into()),
        }
    }
    pub(crate) fn reference_raw(&self, index: usize) -> Result<Value> {
        if index >= self.len {
            return Err("image cons index out of range".into());
        }
        Ok(Value::reference(IMAGE | index, 3))
    }
    pub(crate) fn string_reference_raw(&self, index: usize) -> Result<Value> {
        if index >= self.strings {
            return Err("image string index out of range".into());
        }
        Ok(Value::reference(IMAGE | index, 0))
    }
    /// Authenticated pages actually accessed, not a count of OS page faults.
    pub fn verified_pages(&self) -> usize {
        self.integrity.as_ref().map_or(0, |i| {
            i.verified
                .iter()
                .filter(|v| v.load(std::sync::atomic::Ordering::Acquire))
                .count()
        })
    }
    pub fn mapped_bytes(&self) -> usize {
        self.data.len()
    }
    fn pair(&self, index: usize) -> Result<(Value, Value)> {
        if index >= self.len {
            return Err("image cons index out of range".into());
        }
        let at = self.offset + index * 16;
        self.verify(at, at + 16)?;
        let data = self.data();
        let decode = |word: u64| -> Result<Value> {
            if self.legacy_fixnums {
                match word & 7 {
                    1 => return Value::integer((word as i64) >> 3),
                    5 => return Err("legacy image edge contains private cell".into()),
                    _ => {}
                }
            }
            Ok(Value(word))
        };
        let pair = (
            decode(u64::from_le_bytes(data[at..at + 8].try_into().unwrap()))?,
            decode(u64::from_le_bytes(
                data[at + 8..at + 16].try_into().unwrap(),
            ))?,
        );
        self.validate_edge(pair.0)?;
        self.validate_edge(pair.1)?;
        Ok(pair)
    }
    pub(super) fn string(&self, index: usize) -> Result<&str> {
        let (start, end) = self.string_range(index)?;
        self.verify(start, end)?;
        std::str::from_utf8(self.data().get(start..end).ok_or("string outside image blob")?)
            .map_err(|_| "image string is not UTF-8".into())
    }
    /// The character at byte AT of string INDEX and its width in bytes, or
    /// None at its end, for a reader that has had the string whole from
    /// `string`: the string's record and bounds and the pages under the
    /// character are checked again, but not the whole text.
    pub(super) fn string_char(&self, index: usize, at: usize) -> Result<Option<(u32, usize)>> {
        let (start, end) = self.string_range(index)?;
        let from = start.checked_add(at).ok_or("string offset overflow")?;
        if from >= end {
            return Ok(None);
        }
        let lead = *self.data().get(from).ok_or("string outside image blob")?;
        let width = match lead { 0..=0x7f => 1, 0xc0..=0xdf => 2, 0xe0..=0xef => 3, _ => 4 };
        let to = end.min(from + width);
        self.verify(from, to)?;
        Ok(Some(crate::lstring::string_char(&self.data()[from..to])))
    }
    /// String INDEX's byte range in the blob, its record checked.
    fn string_range(&self, index: usize) -> Result<(usize, usize)> {
        if index >= self.strings {
            return Err("image string index out of range".into());
        }
        let at = self.offset + (self.len + index) * 16;
        self.verify(at, at + 16)?;
        let data = self.data();
        let offset = usize::try_from(u64::from_le_bytes(data[at..at + 8].try_into().unwrap()))
            .map_err(|_| "string offset overflow")?;
        let len = usize::try_from(u64::from_le_bytes(
            data[at + 8..at + 16].try_into().unwrap(),
        ))
        .map_err(|_| "string length overflow")?;
        let start = self
            .blob
            .checked_add(offset)
            .ok_or("string offset overflow")?;
        let end = start.checked_add(len).ok_or("string length overflow")?;
        Ok((start, end))
    }
}

/// Build-time producer. Source identity is supplied by the compiler/reader owner;
/// it is an ordered declared-input digest, not a path or timestamp.
#[derive(Default)]
pub struct ImageBuilder {
    pub(super) conses: Vec<(Value, Value)>,
    pub(super) strings: Vec<String>,
}
impl ImageBuilder {
    pub(crate) fn string_raw(&mut self, text: &str) -> Value {
        let v = Value::reference(IMAGE | self.strings.len(), 0);
        self.strings.push(text.into());
        v
    }
    pub(crate) fn cons_raw(&mut self, car: Value, cdr: Value) -> Value {
        let v = Value::reference(IMAGE | self.conses.len(), 3);
        self.conses.push((car, cdr));
        v
    }
    pub fn encode(&self, source_digest: [u8; 32]) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        for n in [
            self.conses.len(),
            self.strings.len(),
            self.strings.iter().map(|s| s.len()).sum(),
        ] {
            bytes.extend_from_slice(&(n as u64).to_le_bytes());
        }
        bytes.extend_from_slice(&source_digest);
        for &(a, b) in &self.conses {
            bytes.extend_from_slice(&a.0.to_le_bytes());
            bytes.extend_from_slice(&b.0.to_le_bytes());
        }
        let mut offset = 0u64;
        for s in &self.strings {
            bytes.extend_from_slice(&offset.to_le_bytes());
            bytes.extend_from_slice(&(s.len() as u64).to_le_bytes());
            offset += s.len() as u64;
        }
        for s in &self.strings {
            bytes.extend_from_slice(s.as_bytes());
        }
        bytes
    }
    /// Publish a new immutable inode atomically. Never overwrite an existing
    /// key. The store is content-addressed, so its writes are DESIGN §2.3's
    /// `cache` disposition (`host::kept`): no boundary.
    pub fn publish(&self, store: &Path, source_digest: [u8; 32]) -> Result<String> {
        crate::host::kept(crate::host::Class::Cache, || self.publish_kept(store, source_digest))
    }

    /// `publish`'s work, inside the store's `cache` scope.
    fn publish_kept(&self, store: &Path, source_digest: [u8; 32]) -> Result<String> {
        use std::io::Write;
        crate::host::assert_wrapped(crate::host::Class::Escape);
        let bytes = self.encode(source_digest);
        let mut manifest = MANIFEST.to_vec();
        manifest.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        for page in bytes.chunks(PAGE) {
            manifest.extend_from_slice(&Sha256::digest(page));
        }
        let key = content_key(&manifest);
        // HOST(via publish): the store's entry runs it in host::kept(Cache)
        // HOST(std::fs, acquisition): the code-image store, reached only through the vm2 adapter's --image,
        // --code-image and --cache-store; world builds refuse images (M1)
        std::fs::create_dir_all(store).map_err(|e| e.to_string())?;
        for (name, bytes) in [
            (format!("{key}.pages"), manifest.as_slice()),
            (key.clone(), bytes.as_slice()),
        ] {
            // HOST(std::process::id, pure): the code-image store, reached only through the vm2 adapter's
            // --image, --code-image and --cache-store; world builds refuse images (M1)
            let temporary = store.join(format!(".{name}-{}", std::process::id()));
            // HOST(via publish): the store's entry runs it in host::kept(Cache)
            // HOST(OpenOptions, std::fs, acquisition): the code-image store, reached only through the vm2
            // adapter's --image, --code-image and --cache-store; world builds refuse images (M1)
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(|e| e.to_string())?;
            let result = (|| {
                // HOST(via publish): the store's entry runs it in host::kept(Cache)
                // HOST(escape): writes the code-image store's new file
                file.write_all(bytes).map_err(|e| e.to_string())?;
                // HOST(via publish): the store's entry runs it in host::kept(Cache)
                // HOST(escape): forces the code-image store's writes to disk: no inverse
                file.sync_all().map_err(|e| e.to_string())?;
                // HOST(via publish): the store's entry runs it in host::kept(Cache)
                // HOST(escape): makes the code-image store's new file read-only: metadata others see
                file.set_permissions(std::fs::Permissions::from_mode(0o444))
                    .map_err(|e| e.to_string())?;
                // HOST(via publish): the store's entry runs it in host::kept(Cache)
                // HOST(std::fs, acquisition): the code-image store, reached only through the vm2 adapter's
                // --image, --code-image and --cache-store; world builds refuse images (M1)
                match std::fs::hard_link(&temporary, store.join(&name)) {
                    Ok(()) => (),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        // TODO(#436): the code-image store read by path, unpaired, until the shared-read slice
                        // HOST(std::fs, block): the code-image store, reached only through the vm2
                        // adapter's --image, --code-image and --cache-store; world builds refuse
                        // images (M1); a read by path, which a FIFO there would block
                        if std::fs::read(store.join(&name)).map_err(|e| e.to_string())? != bytes {
                            return Err("existing image content mismatch".into());
                        }
                    }
                    Err(e) => return Err(e.to_string()),
                }
                // TODO(#436): the code-image store opened by path, unpaired, until the shared-read slice
                // HOST(File::open, block): the code-image store, reached only through the vm2 adapter's
                // --image, --code-image and --cache-store; world builds refuse images (M1); a fresh
                // open by path, which a FIFO put at that name would block
                File::open(store)
                    // HOST(via publish): the store's entry runs it in host::kept(Cache)
                    // HOST(escape): forces the code-image store's writes to disk: no inverse
                    .and_then(|d| d.sync_all())
                    .map_err(|e| e.to_string())?;
                Ok(())
            })();
            // HOST(via publish): the store's entry runs it in host::kept(Cache)
            // HOST(std::fs, escape): the code-image store, reached only through the vm2 adapter's --image,
            // --code-image and --cache-store; world builds refuse images (M1)
            let cleanup = std::fs::remove_file(temporary).map_err(|e| e.to_string());
            result?;
            cleanup?;
        }
        Ok(key)
    }
}
/// FILE, a published store entry, mapped read-only and private.
fn map_entry(file: &File) -> Result<memmap2::Mmap> {
    // UNSAFE(no crate maps a file safely: memmap2's map is unsafe, as the file may change)
    // SAFETY: `publish` writes an entry to a temporary, makes it read-only, mode 0444, and
    // links it into place, and nothing writes it again: entries are immutable, which is the
    // store's contract with every process that shares it. `open` checks the length against
    // the authenticated manifest before mapping, and `verify` hashes each page before its
    // first read, so a corrupt entry fails closed instead of being read.
    unsafe { memmap2::MmapOptions::new().map_copy_read_only(file) }.map_err(|e| e.to_string())
}
use std::os::unix::fs::PermissionsExt;
impl Vm {
    pub fn attach_image(&mut self, image: Arc<ImageRegion>) -> Result<()> {
        if self.image.is_some() {
            return Err("image is already attached".into());
        }
        self.image = Some(image);
        Ok(())
    }
    /// V's car and cdr when it is a cons of this VM's own table, read in
    /// place: the case a list walk meets, kept small enough to inline
    /// into it. None for anything else, which `cons_pair` reads.
    /// An image or frozen index (bit 60) is past the table, as is any stale one.
    #[inline]
    pub(crate) fn private_cons(&self, v: Value) -> Option<(Value, Value)> {
        v.index_if(3).and_then(|index| self.conses.get(index)).copied()
    }
    #[inline(always)]
    pub(crate) fn cons_pair(&self, v: Value) -> Result<(Value, Value)> {
        match self.private_cons(v) {
            Some(pair) => Ok(pair),
            None => self.cons_pair_past_table(v),
        }
    }
    /// `cons_pair`, where anything but a cons is no error: a walk to a
    /// list's end builds no refusal (a `Result`'s error is a String).
    #[inline(always)]
    pub(crate) fn cons_pair_if(&self, v: Value) -> Option<(Value, Value)> {
        if !v.tag_is(3) { return None; }
        self.cons_pair(v).ok()
    }
    /// `cons_pair` of anything but a private cons: an image or frozen cons,
    /// or the refusal.
    #[cold]
    #[inline(never)]
    fn cons_pair_past_table(&self, v: Value) -> Result<(Value, Value)> {
        let index = v.index(3)?;
        if index & IMAGE != 0 {
            if crate::frozen::region_of(index) != 0 {
                return self.frozen_cons(index);
            }
            self.image
                .as_ref()
                .ok_or("no image attached")?
                .pair(index & !IMAGE)
        } else {
            self.conses
                .get(index)
                .copied()
                .ok_or_else(|| "invalid private cons".into())
        }
    }
    pub(crate) fn string_value(&self, v: Value) -> Result<&str> {
        let index = v.index(0)?;
        if index & IMAGE == 0 || crate::frozen::region_of(index) != 0 {
            return Err("string required".into());
        }
        self.image
            .as_ref()
            .ok_or("no image attached")?
            .string(index & !IMAGE)
    }
    /// The character at byte AT of V, an image string (`ImageRegion::string_char`).
    pub(crate) fn image_string_char(&self, v: Value, at: usize) -> Result<Option<(u32, usize)>> {
        let index = v.index(0)?;
        if index & IMAGE == 0 || crate::frozen::region_of(index) != 0 {
            return Err("string required".into());
        }
        self.image.as_ref().ok_or("no image attached")?.string_char(index & !IMAGE, at)
    }
    /// V is not a private heap object: a reference into the executable
    /// image (region 0) or a frozen region (`frozen.rs`). Such a value is
    /// never traced, moved or written.
    #[inline(always)]
    pub(super) fn image_value(v: Value) -> bool {
        matches!(v.tag(), 0 | 3) && v.payload() as usize & IMAGE != 0
    }
    /// V is a string of the executable image, which `string_value` reads;
    /// frozen strings are objects (`Vm::object`).
    #[inline(always)]
    pub(super) fn image_string(v: Value) -> bool {
        v.tag() == 0 && v.payload() as usize & IMAGE != 0 && crate::frozen::region_of(v.payload() as usize) == 0
    }
    #[inline(always)]
    pub(super) fn list_limit(&self) -> usize {
        self.conses.len() + self.image.as_ref().map_or(0, |i| i.len) + self.region_conses()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Run F with IMAGE's pages unreadable, so any read of them faults.
    fn unreadable<T>(image: &ImageRegion, f: impl FnOnce() -> T) -> T {
        let protect = |prot| {
            let data = image.data();
            // UNSAFE(no crate changes a mapping's protection safely: rustix's mprotect is unsafe)
            // SAFETY: DATA is IMAGE's whole mapping, page-aligned as mmap returned it, and
            // IMAGE outlives both calls; no reference into it is held while it is unreadable,
            // and F must read none.
            assert_eq!(unsafe { libc::mprotect(data.as_ptr() as *mut _, data.len(), prot) }, 0);
        };
        assert!(matches!(image.data, Bytes::Mapped(_)), "only a mapped image can be made unreadable");
        protect(libc::PROT_NONE);
        let result = f();
        protect(libc::PROT_READ);
        result
    }
    /// BUILDER's image, published to a store of its own and opened from it.
    fn stored(builder: &ImageBuilder, label: &str) -> (Arc<ImageRegion>, std::path::PathBuf) {
        let store = std::env::temp_dir().join(format!("vm2-{label}-{}", std::process::id()));
        let key = builder.publish(&store, [42; 32]).unwrap();
        (ImageRegion::open(&store, &key).unwrap(), store)
    }
    /// A key that is an executable image's multibyte string, its character
    /// bound to a keymap that binds it again, looked up and defined whole:
    /// the walk reads the mapped text once, with its bounds and pages
    /// checked at each event but not the whole string again, so its work
    /// grows linearly (the evaluator's instructions at N and 4N).
    #[test]
    fn an_image_string_key_is_walked_once() {
        let work = |n: usize| -> f64 {
            let mut b = ImageBuilder::default();
            let text = b.string_raw(&"\u{e9}".repeat(n));
            b.cons_raw(text, Value::NIL);
            let (image, store) = stored(&b, &format!("key-walk-{n}"));
            let mut vm = Vm::new();
            vm.attach_image(image.clone()).unwrap();
            vm.declare_special_raw("kw-image-key", image.string_reference_raw(0).unwrap());
            let form = "(let ((m (make-sparse-keymap))) (define-key m (vector ?\\xe9) m) \
                (let* ((before (romacs-instructions)) (found (eq (lookup-key m kw-image-key) m)) \
                       (defined (progn (define-key (make-sparse-keymap) kw-image-key 'ignore) t))) \
                  (list found defined (- (romacs-instructions) before))))";
            let got = vm.eval_source_raw(form).and_then(|v| vm.display(v)).unwrap();
            std::fs::remove_dir_all(store).unwrap();
            let fields: Vec<&str> = got.trim_matches(|c| c == '(' || c == ')').split(' ').collect();
            assert_eq!(fields[..2], ["t", "t"], "the walk reads the image key whole: {got}");
            fields[2].parse().unwrap_or_else(|_| panic!("an instruction count: {got}"))
        };
        let (small, large) = (work(4000), work(16000));
        let exponent = (large / small).ln() / 4f64.ln();
        assert!(exponent <= 1.25, "exponent {exponent:.3} ({small} -> {large} instructions) over 1.25");
    }
    #[test]
    fn invalid_image_edges_and_partial_records_fail_closed() {
        for (i, words) in [
            vec![3u64, 0],
            vec![(1u64 << 63) | 4, 0],
            vec![(1u64 << 63) | 5, 0],
            vec![(1u64 << 63) | (2 << 3) | 3, 0],
            vec![1],
        ]
        .into_iter()
        .enumerate()
        {
            let bytes: Vec<u8> = words.into_iter().flat_map(u64::to_le_bytes).collect();
            assert!(ImageRegion::from_bytes(bytes).is_err(), "case {i}");
        }
    }
    #[test]
    fn collector_never_reads_image_pages_even_on_first_collection() {
        let mut b = ImageBuilder::default();
        b.cons_raw(Value::reference(IMAGE, 3), Value::NIL);
        let (image, store) = stored(&b, "untraced");
        let root = image.reference_raw(0).unwrap();
        let mut vm = Vm::new();
        vm.attach_image(image.clone()).unwrap();
        vm.declare_special_raw("world", root);
        unreadable(&image, || {
            vm.collect(&mut [root]);
            vm.collect(&mut [root]);
        });
        assert_eq!(vm.cons_pair(root).unwrap().0, root);
        assert_eq!(vm.heap_stats().collections, 2);
        std::fs::remove_dir_all(store).unwrap();
    }
    #[test]
    fn strings_in_graphs_are_untraced_and_survive_private_compaction() {
        let mut b = ImageBuilder::default();
        let text = b.string_raw("Greek Ελληνικά 🦀");
        b.cons_raw(text, Value::NIL);
        let (image, store) = stored(&b, "strings");
        let root = image.reference_raw(0).unwrap();
        let mut vm = Vm::new();
        vm.attach_image(image.clone()).unwrap();
        vm.declare_special_raw("world", root);
        vm.declare_special_raw("message", text);
        vm.conses.push((Value::NIL, Value::NIL));
        vm.conses.push((root, text));
        let mut roots = [Value::reference(1, 3), text];
        unreadable(&image, || {
            vm.collect(&mut roots);
            vm.collect(&mut roots);
        });
        assert_eq!(vm.cons_pair(roots[0]).unwrap(), (root, text));
        assert_eq!(vm.string_value(roots[1]).unwrap(), "Greek Ελληνικά 🦀");
        assert_eq!(vm.heap_stats().reclaimed, 1);
        assert!(image.reference_raw(1).is_err());
        assert!(image.string_reference_raw(1).is_err());
        assert!(vm.string_value(root).is_err());
        assert!(vm.cons_pair(text).is_err());
        std::fs::remove_dir_all(store).unwrap();
    }
    #[test]
    fn string_bounds_utf8_and_header_validation() {
        let mut b = ImageBuilder::default();
        let text = b.string_raw("ok");
        b.cons_raw(text, Value::NIL);
        let valid = b.encode([0; 32]);
        for i in 0..4 {
            let mut bytes = valid.clone();
            match i {
                0 => bytes[16..24].copy_from_slice(&u64::MAX.to_le_bytes()),
                1 => bytes[80..88].copy_from_slice(&u64::MAX.to_le_bytes()),
                2 => bytes[88..96].copy_from_slice(&u64::MAX.to_le_bytes()),
                _ => bytes[96] = 255,
            }
            assert!(ImageRegion::from_bytes(bytes).is_err(), "case {i}");
        }
        assert!(ImageRegion::from_bytes(valid[..63].to_vec()).is_err());
        assert_eq!(b.encode([0; 32]), valid);
        assert_ne!(b.encode([1; 32]), valid);
    }
    #[test]
    fn authenticated_pages_still_require_valid_edges_and_utf8() {
        let store = std::env::temp_dir().join(format!("vm2-semantics-{}", std::process::id()));
        let mut b = ImageBuilder::default();
        b.cons_raw(Value(7), Value::NIL);
        let key = b.publish(&store, [0; 32]).unwrap();
        let image = ImageRegion::open(&store, &key).unwrap();
        assert!(image.reference_raw(0).is_ok());
        assert!(image.pair(0).is_err());
        drop(image);
        let mut b = ImageBuilder::default();
        b.string_raw(&"x".repeat(PAGE * 3));
        let key = b.publish(&store, [0; 32]).unwrap();
        let path = store.join(&key);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        use std::os::unix::fs::FileExt;
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all_at(&[255], (PAGE * 2) as u64).unwrap();
        let image = ImageRegion::open(&store, &key).unwrap();
        assert!(image.string_reference_raw(0).is_ok());
        assert!(image.string(0).unwrap_err().contains("hash mismatch"));
        drop(image);
        std::fs::remove_dir_all(store).unwrap();
    }
    #[test]
    fn lazy_corruption_truncation_and_manifest_tampering_fail_closed() {
        use std::os::unix::fs::FileExt;
        let store = std::env::temp_dir().join(format!("vm2-corrupt-{}", std::process::id()));
        let mut b = ImageBuilder::default();
        for _ in 0..32768 {
            b.cons_raw(Value::NIL, Value::NIL);
        }
        let key = b.publish(&store, [7; 32]).unwrap();
        let path = store.join(&key);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all_at(&[255], 64 + 32767 * 16).unwrap();
        let image = ImageRegion::open(&store, &key).unwrap();
        assert_eq!(image.pair(0).unwrap(), (Value::NIL, Value::NIL));
        assert!(image.pair(32767).unwrap_err().contains("hash mismatch"));
        assert!(image.pair(32767).is_err());
        drop(image);
        file.set_len(8192).unwrap();
        assert!(ImageRegion::open(&store, &key).is_err());
        let manifest = store.join(format!("{key}.pages"));
        std::fs::remove_file(&manifest).unwrap();
        std::fs::write(&manifest, b"VM2PAGE1").unwrap();
        assert!(ImageRegion::open(&store, &key).is_err());
        std::fs::remove_dir_all(store).unwrap();
    }
    #[test]
    fn opening_large_image_faults_only_header_pages() {
        let store = std::env::temp_dir().join(format!("vm2-demand-{}", std::process::id()));
        let mut b = ImageBuilder::default();
        for _ in 0..524288 {
            b.cons_raw(Value::NIL, Value::NIL);
        }
        let key = b.publish(&store, [9; 32]).unwrap();
        let image = ImageRegion::open(&store, &key).unwrap();
        let address = image.data().as_ptr() as usize;
        let smaps = std::fs::read_to_string("/proc/self/smaps").unwrap();
        let mut selected = false;
        let mut rss = None;
        for line in smaps.lines() {
            if let Some(range) = line.split_whitespace().next().filter(|s| s.contains('-')) {
                let (a, z) = range.split_once('-').unwrap();
                if let (Ok(a), Ok(z)) = (usize::from_str_radix(a, 16), usize::from_str_radix(z, 16))
                {
                    selected = a <= address && address < z;
                }
            }
            if selected && line.starts_with("Rss:") {
                rss = Some(
                    line.split_whitespace()
                        .nth(1)
                        .unwrap()
                        .parse::<usize>()
                        .unwrap(),
                );
                break;
            }
        }
        println!(
            "mapping bytes={} startup_rss_kib={}",
            image.mapped_bytes(),
            rss.unwrap()
        );
        assert!(
            rss.unwrap() <= 256,
            "mapping RSS {} KiB exceeds header fault budget",
            rss.unwrap()
        );
        assert_eq!(image.pair(524287).unwrap(), (Value::NIL, Value::NIL));
        drop(image);
        std::fs::remove_dir_all(store).unwrap();
    }
    #[test]
    fn executable_image_is_untraced_before_and_after_lazy_lowering() {
        let store = std::env::temp_dir().join(format!("vm2-code-untraced-{}", std::process::id()));
        let mut source = Vm::new();
        let cold = source
            .compile(
                &Form::from_json(
                    serde_json::json!(["quote", ["cold-symbol", {"string":"cold text"}]] ),
                )
                .unwrap(),
            )
            .unwrap();
        let entry = source
            .compile(
                &Form::from_json(
                    serde_json::json!(["quote", ["live-symbol", {"string":"live text"}]] ),
                )
                .unwrap(),
            )
            .unwrap();
        let key = source.publish_code_image(&store, entry, [0; 32]).unwrap();
        let image = ImageRegion::open(&store, &key).unwrap();
        let (mut vm, entry) = Vm::from_code_image(image.clone(), [0; 32]).unwrap();
        assert_eq!(vm.image_functions_materialized(), 0);
        unreadable(&image, || vm.collect(&mut []));
        let root = vm.execute_raw(entry).unwrap();
        assert!(!Vm::image_value(root), "EXECUTABLE_ROOT_PRIVATE");
        vm.conses.push((Value::NIL, Value::NIL));
        let holder = Value::reference(vm.conses.len(), 3);
        vm.conses.push((root, Value::NIL));
        let mut roots = [holder, root];
        unreadable(&image, || {
            vm.collect(&mut roots);
            vm.collect(&mut roots);
        });
        assert_eq!(vm.image_functions_materialized(), 1);
        assert_eq!(vm.cons_pair(roots[0]).unwrap().0, roots[1], "HOLDER_FORWARDED_CHILD");
        assert_eq!(vm.display(roots[1]).unwrap(), "(live-symbol \"live text\")");
        let result = vm.execute_raw(cold).unwrap();
        assert_eq!(vm.display(result).unwrap(), "(cold-symbol \"cold text\")");
        std::fs::remove_dir_all(store).unwrap();
    }
    #[test]
    fn content_addressed_publication_reuse_and_corruption_fail_closed() {
        let store = std::env::temp_dir().join(format!("vm2-store-{}", std::process::id()));
        let mut b = ImageBuilder::default();
        b.string_raw("sentinel");
        let key = b.publish(&store, [1; 32]).unwrap();
        assert_eq!(b.publish(&store, [1; 32]).unwrap(), key);
        assert!(ImageRegion::open(&store, "../escape").is_err());
        assert!(ImageRegion::open(&store, &"0".repeat(64)).is_err());
        let image = ImageRegion::open(&store, &key).unwrap();
        assert_eq!(image.string(0).unwrap(), "sentinel");
        drop(image);
        std::fs::remove_file(store.join(&key)).unwrap();
        std::fs::write(store.join(&key), b.encode([2; 32])).unwrap();
        assert!(ImageRegion::open(&store, &key).is_err());
        assert!(b.publish(&store, [1; 32]).is_err());
        std::fs::remove_dir_all(store).unwrap();
    }
}

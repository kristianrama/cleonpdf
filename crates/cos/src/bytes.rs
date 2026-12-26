//! Stream data that can share a larger buffer instead of copying out of it.

use std::ops::{Deref, Range};
use std::sync::Arc;

/// A stream's bytes: a buffer of their own, or a range of a larger shared buffer. Streams read
/// from a file point into the file's bytes, which the document keeps anyway, so caching a
/// parsed stream costs its dictionary and not a second copy of its data.
#[derive(Clone, Default)]
pub struct Bytes {
    buf: Arc<Vec<u8>>,
    range: Range<usize>,
}

impl Bytes {
    /// `range` of `buf`, without copying; `None` when the range is not within `buf`.
    pub(crate) fn view(buf: &Arc<Vec<u8>>, range: Range<usize>) -> Option<Self> {
        (range.start <= range.end && range.end <= buf.len()).then(|| Self { buf: buf.clone(), range })
    }

    /// Whether these bytes keep alive a larger buffer than themselves that isn't `owner`.
    pub(crate) fn borrows_other_than(&self, owner: &Arc<Vec<u8>>) -> bool {
        self.range.len() < self.buf.len() && !Arc::ptr_eq(&self.buf, owner)
    }

    /// Whether these bytes are a view into `buf` that reaches past its first `len` bytes.
    pub(crate) fn reaches_past(&self, buf: &Arc<Vec<u8>>, len: usize) -> bool {
        Arc::ptr_eq(&self.buf, buf) && self.range.end > len
    }

    /// Whether these bytes are (a view into) `buf`, holding no memory of their own.
    pub(crate) fn shares(&self, buf: &Arc<Vec<u8>>) -> bool {
        Arc::ptr_eq(&self.buf, buf)
    }

    /// The same range of `buf`, another buffer that holds the same bytes there; a copy when `buf`
    /// is too short.
    pub(crate) fn moved_to(&self, buf: &Arc<Vec<u8>>) -> Self {
        Self::view(buf, self.range.clone()).unwrap_or_else(|| self.detached())
    }

    /// The same bytes, in a buffer of their own.
    pub(crate) fn detached(&self) -> Self {
        Self::from(self.to_vec())
    }

    /// The same range of `buf`, unchecked: reads as empty while `buf` is too short. Only for
    /// [`crate::Document::extend_in_place`], which holds the file in no other place for a moment
    /// and puts these views back on it afterwards.
    pub(crate) fn rehomed(&self, buf: &Arc<Vec<u8>>) -> Self {
        Self { buf: buf.clone(), range: self.range.clone() }
    }
}

/// A document's file: the first `len` bytes of a buffer it may share with a longer file that
/// begins with it. A working file is the original followed by a revision with the edits, so the
/// original and the working file can be one buffer, and an undo state from before a save can stay
/// on the file saved since (gap 13). Reads see only the first `len` bytes.
#[derive(Clone)]
pub(crate) struct FileBytes {
    buf: Arc<Vec<u8>>,
    len: usize,
}

impl FileBytes {
    /// All of `buf`.
    pub(crate) fn whole(buf: Arc<Vec<u8>>) -> Self {
        let len = buf.len();
        Self { buf, len }
    }

    /// The buffer, which may go on past these bytes.
    pub(crate) fn buffer(&self) -> &Arc<Vec<u8>> {
        &self.buf
    }

    /// Whether the buffer holds nothing after these bytes.
    pub(crate) fn is_whole(&self) -> bool {
        self.buf.len() == self.len
    }

    /// These bytes as a buffer of their own: the buffer itself when it holds nothing more, a
    /// copy otherwise.
    pub(crate) fn to_arc(&self) -> Arc<Vec<u8>> {
        if self.is_whole() { self.buf.clone() } else { Arc::new(self.to_vec()) }
    }

    /// The same bytes in `buf`, which must begin with them (unchecked: see [`Bytes::rehomed`]).
    pub(crate) fn rehomed(&self, buf: &Arc<Vec<u8>>) -> Self {
        Self { buf: buf.clone(), len: self.len }
    }
}

impl Deref for FileBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        // `len` never passes the end of the buffer but while it is held elsewhere for a moment
        // ([`Bytes::rehomed`]); the whole buffer, then empty, keeps this panic-free.
        self.buf.get(..self.len).unwrap_or(&self.buf)
    }
}

impl From<Vec<u8>> for Bytes {
    fn from(v: Vec<u8>) -> Self {
        let range = 0..v.len();
        Self { buf: Arc::new(v), range }
    }
}

impl From<Arc<Vec<u8>>> for Bytes {
    fn from(buf: Arc<Vec<u8>>) -> Self {
        let range = 0..buf.len();
        Self { buf, range }
    }
}

impl Deref for Bytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        // `view` and `From` only build in-bounds ranges; an empty slice keeps this panic-free.
        self.buf.get(self.range.clone()).unwrap_or_default()
    }
}

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl PartialEq for Bytes {
    fn eq(&self, other: &Self) -> bool {
        (Arc::ptr_eq(&self.buf, &other.buf) && self.range == other.range) || **self == **other
    }
}

impl Eq for Bytes {}

impl std::fmt::Debug for Bytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_share_their_buffer_and_compare_by_content() {
        let file = Arc::new(b"0123456789".to_vec());
        let view = Bytes::view(&file, 2..5).expect("in range");
        assert_eq!(&*view, b"234");
        assert_eq!(view.as_ptr(), file[2..].as_ptr(), "no copy");
        assert_eq!(view, Bytes::from(b"234".to_vec()));
        assert!(Bytes::view(&file, 5..11).is_none() && Bytes::view(&file, Range { start: 6, end: 5 }).is_none());
        let other = Arc::new(Vec::new());
        assert!(view.borrows_other_than(&other) && !view.borrows_other_than(&file));
        let own = view.detached();
        assert!(!own.borrows_other_than(&other) && own == view && own.as_ptr() != view.as_ptr());
        assert!(!Bytes::from(file.clone()).borrows_other_than(&other), "a whole buffer is its own");
    }
}

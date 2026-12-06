//! An object read a piece at a time, as [`store::Handle::try_stream()`](crate::store::Handle::try_stream()) and
//! [`loose::Store::try_stream()`](crate::loose::Store::try_stream()) give it.

use std::{
    fs::File,
    io::{self, BufReader, Read},
};

/// The most bytes that a stream reads from its file at a time.
pub(crate) const PIECE: usize = 64 * 1024;

/// An object's content, read a piece at a time, with its type and size known before its first byte.
///
/// From a loose file or from the entry of a pack that holds the object whole, the content is inflated as it's read, and
/// no more of it is held than a piece. Every fault of the stored bytes is an error of a read, and never a short read: a
/// zlib stream that ends before the object's size or holds more, that isn't valid zlib data or whose checksum doesn't
/// match, and a file that ends before its stream does. The end of the stream and its checksum are checked before the
/// read that gives the object's last byte returns.
///
/// An object that a pack holds as a delta is rebuilt in memory first, whole, as Git rebuilds it to read it, and
/// [`held_in_memory()`](Self::held_in_memory()) says so. Git makes no delta of a blob over `core.bigFileThreshold`,
/// 512 MiB unless a repository sets it, in a pack that it writes, which bounds what such a stream holds of that pack;
/// a pack kept as it was fetched may hold a bigger delta.
pub struct Stream {
    kind: gix_object::Kind,
    size: u64,
    content: Content,
}

/// Where a [`Stream`]'s content comes from.
enum Content {
    /// From a loose file or a pack's entry, inflated as it's read.
    Inflating(gix_zlib::stream::inflate::Content<BufReader<File>>),
    /// Rebuilt in memory, whole.
    InMemory(io::Cursor<Vec<u8>>),
}

impl Stream {
    /// The object of `kind` and `size` bytes whose content `content` inflates from its file as it's read.
    pub(crate) fn inflating(
        kind: gix_object::Kind,
        size: u64,
        content: gix_zlib::stream::inflate::Content<BufReader<File>>,
    ) -> Self {
        Stream {
            kind,
            size,
            content: Content::Inflating(content),
        }
    }

    /// The object of `kind` whose content `data` holds, rebuilt in memory.
    pub(crate) fn in_memory(kind: gix_object::Kind, data: Vec<u8>) -> Self {
        Stream {
            kind,
            size: data.len() as u64,
            content: Content::InMemory(io::Cursor::new(data)),
        }
    }

    /// The object's type.
    pub fn kind(&self) -> gix_object::Kind {
        self.kind
    }

    /// The object's size, the bytes of its content.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Whether the object was rebuilt in memory, whole, to be read, as an object that a pack holds as a delta is.
    pub fn held_in_memory(&self) -> bool {
        matches!(self.content, Content::InMemory(_))
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &mut self.content {
            Content::Inflating(content) => content.read(buf),
            Content::InMemory(content) => content.read(buf),
        }
    }
}

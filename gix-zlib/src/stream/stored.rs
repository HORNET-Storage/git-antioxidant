//! Writing zlib streams of stored blocks, which hold their content as it is, uncompressed.
//!
//! The length of such a stream follows from the length of its content alone, so that it's known before the content is
//! read: a writer of a pack can say how long an entry is before its first byte, and content that doesn't compress, or
//! that is too large to wait for a compressor, costs no compressor's time on its way. Git and every zlib read it as any
//! other zlib stream.

use std::io;

/// The most content that one stored block holds, as the deflate format's 16-bit length allows.
pub const BLOCK: usize = 65_535;

/// The two bytes of a zlib stream's header: deflate with a window of 32 KiB, flagged as written at the fastest level,
/// whose check makes the two bytes, read as one number, a multiple of 31, as zlib writes them for level 0.
const HEADER: [u8; 2] = [0x78, 0x01];

/// The bytes of the header of each stored block: whether it's the last block, then the length of its content and the
/// complement of that length, each in two bytes, least significant first.
const BLOCK_HEADER: usize = 5;

/// The bytes of the Adler-32 checksum of the content, which ends the stream.
const CHECKSUM: u64 = 4;

/// The length of the zlib stream of stored blocks that [`Write`] makes of `content_len` bytes of content: its header of
/// two bytes, a header of five bytes before each block of at most [`BLOCK`] bytes, of which there is one at least, the
/// content, and its Adler-32 checksum in four bytes. `None` where that doesn't fit into 64 bits.
pub fn len(content_len: u64) -> Option<u64> {
    let blocks = content_len.div_ceil(BLOCK as u64).max(1);
    blocks
        .checked_mul(BLOCK_HEADER as u64)?
        .checked_add(content_len)?
        .checked_add(HEADER.len() as u64 + CHECKSUM)
}

/// Writes content whose length is known before it's written as a zlib stream of stored blocks to `W`, a piece at a time,
/// holding none of it: each block's header goes out before its content, and the last block is marked as the last, so
/// that the stream takes exactly [`len()`] bytes.
///
/// [`finish()`](Self::finish()) ends the stream with the checksum of the content once all of it was written. Content
/// beyond the length that the stream was made for is refused as it's written, and content that ends before it is
/// refused by `finish()`.
pub struct Write<W> {
    inner: W,
    /// The bytes of the content still to come.
    left: u64,
    /// The bytes of the current block still to come, after its header was written.
    in_block: usize,
    /// Whether the stream's header was written.
    started: bool,
    /// Whether a block's header was written.
    blocks: bool,
    /// The Adler-32 checksum of the content written so far.
    adler: u32,
}

impl<W: io::Write> Write<W> {
    /// Write a stream of exactly `content_len` bytes of content to `inner`.
    pub fn new(inner: W, content_len: u64) -> Self {
        Write {
            inner,
            left: content_len,
            in_block: 0,
            started: false,
            blocks: false,
            adler: 1,
        }
    }

    /// End the stream with the checksum of its content, once all of the content was written, and return the inner
    /// writer. Content that ended before the length that the stream was made for is an error.
    pub fn finish(mut self) -> io::Result<W> {
        if self.left > 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!(
                    "The content of a stored zlib stream ended {} bytes before the length that the stream was made for",
                    self.left
                ),
            ));
        }
        self.start()?;
        if !self.blocks {
            // Content of no bytes still takes one block, the last, which is empty.
            self.inner.write_all(&block_header(0, true))?;
        }
        self.inner.write_all(&self.adler.to_be_bytes())?;
        Ok(self.inner)
    }

    fn start(&mut self) -> io::Result<()> {
        if !self.started {
            self.inner.write_all(&HEADER)?;
            self.started = true;
        }
        Ok(())
    }
}

impl<W: io::Write> io::Write for Write<W> {
    /// Write all of `buf` as content of the stream, or refuse it if it's more than the content still to come.
    fn write(&mut self, mut buf: &[u8]) -> io::Result<usize> {
        let len = buf.len();
        if len as u64 > self.left {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{len} bytes of content were given to a stored zlib stream that has room for {} more",
                    self.left
                ),
            ));
        }
        if len > 0 {
            self.start()?;
        }
        while !buf.is_empty() {
            if self.in_block == 0 {
                let block = self.left.min(BLOCK as u64) as usize;
                self.inner.write_all(&block_header(block, block as u64 == self.left))?;
                self.blocks = true;
                self.in_block = block;
            }
            let piece = self.in_block.min(buf.len());
            self.inner.write_all(&buf[..piece])?;
            self.adler = zlib_rs::adler32::adler32(self.adler, &buf[..piece]);
            self.in_block -= piece;
            self.left -= piece as u64;
            buf = &buf[piece..];
        }
        Ok(len)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// The header of a stored block of `len` bytes of content, which is the stream's last if `last` is set.
fn block_header(len: usize, last: bool) -> [u8; BLOCK_HEADER] {
    let len = u16::try_from(len).expect("a stored block holds at most 65535 bytes");
    let [low, high] = len.to_le_bytes();
    let [not_low, not_high] = (!len).to_le_bytes();
    [u8::from(last), low, high, not_low, not_high]
}

use gix_error::Result;
use std::io::{Read, Write};

use gix_error::{ResultExt, bail, ensure, message};

use crate::{
    data::{entry::Header, output},
    exact_vec,
};

/// An implementation of [`Iterator`] to write [encoded entries][output::Entry] to an inner implementation each time
/// `next()` is called.
pub struct FromEntriesIter<I, W> {
    /// An iterator for input [`output::Entry`] instances
    pub input: I,
    /// A way of writing encoded bytes.
    output: gix_hash::io::Write<W>,
    /// Our trailing hash when done writing all input entries
    trailer: Option<gix_hash::ObjectId>,
    /// The amount of objects in the iteration and the version of the packfile to be written.
    /// Will be `None` to signal the header was written already.
    header_info: Option<(crate::data::Version, u32)>,
    /// The pack data version with which pack entries should be written.
    entry_version: crate::data::Version,
    /// The amount of written bytes thus far
    written: u64,
    /// Required to quickly find offsets by object IDs, as future objects may refer to those in the past to become a delta offset base.
    /// It stores the pack offsets at which objects begin.
    /// Additionally we store if an object was invalid, and if so we will not write it nor will we allow delta objects to it.
    pack_offsets_and_validity: Vec<(u64, bool)>,
    /// If we are done, no additional writes will occur
    is_done: bool,
}

impl<I, W> FromEntriesIter<I, W>
where
    I: Iterator<Item = Result<Vec<output::Entry>>>,
    W: std::io::Write,
{
    /// Create a new instance reading [entries][output::Entry] from an `input` iterator and write pack data bytes to
    /// `output` writer, resembling a pack of `version` with exactly `num_entries` amount of objects contained in it.
    /// `object_hash` is the kind of hash to use for the pack checksum and maybe other places, depending on the version.
    ///
    /// The input chunks are expected to be sorted already. You can use the [`InOrderIter`][gix_parallel::InOrderIter] to assure
    /// this happens on the fly holding entire chunks in memory as long as needed for them to be dispensed in order.
    pub fn new(
        input: I,
        output: W,
        num_entries: u32,
        version: crate::data::Version,
        object_hash: gix_hash::Kind,
    ) -> Self {
        FromEntriesIter {
            input,
            output: gix_hash::io::Write::new(output, object_hash),
            trailer: None,
            entry_version: version,
            pack_offsets_and_validity: exact_vec(num_entries as usize),
            written: 0,
            header_info: Some((version, num_entries)),
            is_done: false,
        }
    }

    /// Consume this instance and return the `output` implementation.
    ///
    /// _Note_ that the `input` iterator can be moved out of this instance beforehand.
    pub fn into_write(self) -> W {
        self.output.inner
    }

    /// Returns the trailing hash over all written entries once done.
    /// It's `None` if we are not yet done writing.
    pub fn digest(&self) -> Option<gix_hash::ObjectId> {
        self.trailer
    }

    fn next_inner(&mut self) -> Result<u64> {
        let previous_written = self.written;
        if let Some((version, num_entries)) = self.header_info.take() {
            let header_bytes = crate::data::header::encode(version, num_entries);
            self.output
                .write_all(&header_bytes[..])
                .map_err(gix_hash::io::from_std_io)?;
            self.written += header_bytes.len() as u64;
        }
        match self.input.next() {
            Some(entries) => {
                for entry in entries.or_raise(|| message("Pack entry input iterator failed"))? {
                    if entry.is_invalid() {
                        self.pack_offsets_and_validity.push((0, false));
                        continue;
                    }
                    self.pack_offsets_and_validity.push((self.written, true));
                    let header = entry.to_entry_header(self.entry_version, |index| {
                        let (base_offset, is_valid_object) = self.pack_offsets_and_validity[index];
                        if !is_valid_object {
                            unreachable!("if you see this the object database is correct as a delta refers to a non-existing object")
                        }
                        self.written - base_offset
                    });
                    self.written += header
                        .write_to(entry.decompressed_size as u64, &mut self.output)
                        .map_err(gix_hash::io::from_std_io)? as u64;
                    self.written += std::io::copy(&mut &*entry.compressed_data, &mut self.output)
                        .map_err(gix_hash::io::from_std_io)?;
                }
            }
            None => {
                let digest = self.output.hash.clone().try_finalize()?;
                self.output
                    .inner
                    .write_all(digest.as_slice())
                    .map_err(gix_hash::io::from_std_io)?;
                self.written += digest.as_slice().len() as u64;
                self.output.inner.flush().map_err(gix_hash::io::from_std_io)?;
                self.is_done = true;
                self.trailer = Some(digest);
            }
        }
        Ok(self.written - previous_written)
    }
}

impl<I, W> Iterator for FromEntriesIter<I, W>
where
    I: Iterator<Item = Result<Vec<output::Entry>>>,
    W: std::io::Write,
{
    /// The amount of bytes written to `out` if `Ok` or the error `E` received from the input.
    type Item = Result<u64>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.is_done {
            return None;
        }
        Some(match self.next_inner() {
            Err(err) => {
                self.is_done = true;
                Err(err)
            }
            Ok(written) => Ok(written),
        })
    }
}

/// How many bytes of content [`Writer`] reads at a time from an object's stream, and so the most of it that it holds.
const PIECE: usize = 64 * 1024;

/// Writes a pack to `W` one entry at a time, hashing it as it goes: entries held in memory, as [`FromEntriesIter`] writes
/// them, and whole objects whose content a reader gives a piece at a time, of which no more than a piece is held.
///
/// [`new()`](Self::new()) writes the header, which names the number of entries that the pack is made for, and
/// [`finish()`](Self::finish()) writes the trailer, the hash of every byte before it, once that many were written.
/// An object from a stream is written compressed as it's read ([`write_from_stream()`](Self::write_from_stream())), or
/// as it is, in stored blocks, which takes a length that's known from its size before its content is read
/// ([`write_stored_from_stream()`](Self::write_stored_from_stream()), [`stored_entry_len()`]): a pack's length, and so
/// its trailer's place, can then be known before it's written.
pub struct Writer<W> {
    output: gix_hash::io::Write<W>,
    entry_version: crate::data::Version,
    num_entries: u32,
    /// The offset of each entry written so far, by its index, by which a delta after it names it as its base.
    pack_offsets: Vec<u64>,
    written: u64,
    /// Set once writing an entry fails mid-stream, leaving the output partially written.
    failed: bool,
}

impl<W: Write> Writer<W> {
    /// Write the header of a pack of `version` that holds `num_entries` entries to `output`, whose trailer is a hash of
    /// `object_hash`.
    pub fn new(
        output: W,
        num_entries: u32,
        version: crate::data::Version,
        object_hash: gix_hash::Kind,
    ) -> Result<Self> {
        let mut output = gix_hash::io::Write::new(output, object_hash);
        let header = crate::data::header::encode(version, num_entries);
        output.write_all(&header).map_err(gix_hash::io::from_std_io)?;
        Ok(Writer {
            output,
            entry_version: version,
            num_entries,
            pack_offsets: exact_vec(num_entries as usize),
            written: header.len() as u64,
            failed: false,
        })
    }

    /// The bytes of the pack written so far.
    pub fn written(&self) -> u64 {
        self.written
    }

    /// Write `entry`, held in memory: a whole object, or a delta whose base is an entry that this writer wrote before it,
    /// named by its index, or an object named by its id. Returns the bytes that it took.
    pub fn write_entry(&mut self, entry: &output::Entry) -> Result<u64> {
        self.ensure_room()?;
        ensure!(
            !entry.is_invalid(),
            "The entry of {} holds no object, and can't be written",
            entry.id
        );
        if let output::entry::Kind::DeltaRef { object_index } = entry.kind {
            ensure!(
                object_index < self.pack_offsets.len(),
                "The delta of {} names the entry {object_index} as its base, which isn't written before it",
                entry.id
            );
        }
        let offset = self.written;
        let header = entry.to_entry_header(self.entry_version, |index| offset - self.pack_offsets[index]);
        self.failed = true;
        let header_len = header
            .write_to(entry.decompressed_size as u64, &mut self.output)
            .map_err(gix_hash::io::from_std_io)? as u64;
        self.output
            .write_all(&entry.compressed_data)
            .map_err(gix_hash::io::from_std_io)?;
        self.failed = false;
        Ok(self.wrote(offset, header_len + entry.compressed_data.len() as u64))
    }

    /// Write a whole object of `kind` whose `size` bytes `content` gives a piece at a time, compressed at `compression`
    /// as it's read, so that no more of it than a piece is held. The content must be exactly `size` bytes: a stream that
    /// ends before, or gives more, is an error, and so is any error of the stream. Returns the bytes that it took.
    pub fn write_from_stream(
        &mut self,
        kind: gix_object::Kind,
        size: u64,
        content: &mut dyn Read,
        compression: gix_zlib::Compression,
    ) -> Result<u64> {
        self.ensure_room()?;
        self.failed = true;
        let offset = self.written;
        let mut counted = Counted {
            inner: &mut self.output,
            count: 0,
        };
        Header::of(kind)
            .write_to(size, &mut counted)
            .map_err(gix_hash::io::from_std_io)?;
        let mut compressed = gix_zlib::stream::deflate::Write::new(&mut counted, compression);
        copy_exactly(content, size, &mut compressed)?;
        // Flushing the compressor ends its stream.
        compressed.flush().map_err(gix_hash::io::from_std_io)?;
        drop(compressed);
        let len = counted.count;
        self.failed = false;
        Ok(self.wrote(offset, len))
    }

    /// Write a whole object as [`write_from_stream()`](Self::write_from_stream()) does, but as it is, in stored blocks,
    /// uncompressed: it takes exactly [`stored_entry_len()`] bytes, which are known from its `size` before its content
    /// is read. Returns the bytes that it took.
    pub fn write_stored_from_stream(
        &mut self,
        kind: gix_object::Kind,
        size: u64,
        content: &mut dyn Read,
    ) -> Result<u64> {
        self.ensure_room()?;
        self.failed = true;
        let offset = self.written;
        let mut counted = Counted {
            inner: &mut self.output,
            count: 0,
        };
        Header::of(kind)
            .write_to(size, &mut counted)
            .map_err(gix_hash::io::from_std_io)?;
        let mut stored = gix_zlib::stream::stored::Write::new(&mut counted, size);
        copy_exactly(content, size, &mut stored)?;
        stored.finish().map_err(gix_hash::io::from_std_io)?;
        let len = counted.count;
        self.failed = false;
        Ok(self.wrote(offset, len))
    }

    /// Write the pack's trailer, the hash of every byte before it, once the number of entries that the pack was made for
    /// were written, and return the output with that hash.
    pub fn finish(mut self) -> Result<(W, gix_hash::ObjectId)> {
        ensure!(
            !self.failed,
            "Cannot finish pack writer after an earlier write failed mid-entry"
        );
        ensure!(
            self.pack_offsets.len() == self.num_entries as usize,
            "The pack was made for {} entries, and {} were written",
            self.num_entries,
            self.pack_offsets.len()
        );
        let digest = self.output.hash.clone().try_finalize()?;
        self.output
            .inner
            .write_all(digest.as_slice())
            .map_err(gix_hash::io::from_std_io)?;
        self.output.inner.flush().map_err(gix_hash::io::from_std_io)?;
        Ok((self.output.inner, digest))
    }

    fn ensure_room(&self) -> Result<()> {
        ensure!(
            !self.failed,
            "Cannot continue writing pack after an earlier write failed mid-entry"
        );
        ensure!(
            self.pack_offsets.len() < self.num_entries as usize,
            "The pack was made for {} entries, and holds them all already",
            self.num_entries
        );
        Ok(())
    }

    /// Record the entry that was written at `offset`, which took `len` bytes, and return them.
    fn wrote(&mut self, offset: u64, len: u64) -> u64 {
        self.pack_offsets.push(offset);
        self.written += len;
        len
    }
}

/// The bytes that the entry of a whole object of `size` bytes takes as [`Writer::write_stored_from_stream()`] writes it:
/// its header and its content in stored blocks. `None` where that doesn't fit into 64 bits.
pub fn stored_entry_len(size: u64) -> Option<u64> {
    (Header::Blob.size(size) as u64).checked_add(gix_zlib::stream::stored::len(size)?)
}

impl Header {
    /// The header of an entry that holds a whole object of `kind`.
    fn of(kind: gix_object::Kind) -> Self {
        match kind {
            gix_object::Kind::Commit => Header::Commit,
            gix_object::Kind::Tree => Header::Tree,
            gix_object::Kind::Blob => Header::Blob,
            gix_object::Kind::Tag => Header::Tag,
        }
    }
}

/// Copy exactly `size` bytes of `content` to `out`, a piece at a time, and check that `content` ends there.
fn copy_exactly(content: &mut dyn Read, size: u64, out: &mut dyn Write) -> Result<()> {
    let mut piece = vec![0; usize::try_from(size).map_or(PIECE, |size| size.clamp(1, PIECE))];
    let mut left = size;
    while left > 0 {
        let want = piece.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let read = match content.read(&mut piece[..want]) {
            Ok(0) => bail!(message!("The content ended after {} of its {size} bytes", size - left)),
            Ok(read) => read,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => {
                return Err(err)
                    .or_raise(|| message!("Could not read the content, after {} of its {size} bytes", size - left));
            }
        };
        out.write_all(&piece[..read]).map_err(gix_hash::io::from_std_io)?;
        left -= read as u64;
    }
    loop {
        match content.read(&mut piece[..1]) {
            Ok(0) => return Ok(()),
            Ok(_) => bail!(message!("The content holds more than its {size} bytes")),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => {
                return Err(err).or_raise(|| message!("Could not read the end of the content, after its {size} bytes"));
            }
        }
    }
}

/// A writer that counts the bytes written through it.
struct Counted<'a, W> {
    inner: &'a mut W,
    count: u64,
}

impl<W: Write> Write for Counted<'_, W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.count += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

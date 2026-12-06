//! Reading an object a piece at a time, wherever the store holds it.

use std::{
    io::{BufReader, Seek, SeekFrom},
    ops::Deref,
    path::PathBuf,
};

use gix_error::{Message, Result, ResultExt};

use crate::{Stream, store::handle, stream::PIECE};

/// Where [`super::Handle::try_stream()`] found an object.
enum Found {
    /// In the entry of a pack that holds it whole: the pack's data file, the offset of the entry's compressed data, and
    /// the object's kind and size.
    Whole {
        pack: PathBuf,
        data_offset: u64,
        kind: gix_object::Kind,
        size: u64,
    },
    /// In a pack that holds it as a delta.
    Delta,
    /// In a loose object database, which gives it as a stream of its file.
    Loose(Stream),
}

impl<S> super::Handle<S>
where
    S: Deref<Target = super::Store> + Clone,
{
    /// Return the object identified by `id` as a [`Stream`] that reads it a piece at a time, with its kind and size known
    /// before its first byte, or `None` if no object directory holds it and the store's [promisor](crate::Promisor),
    /// if this handle asks it, doesn't give it.
    ///
    /// An object that a pack holds whole is read from the pack's data file, and a loose object from its file, each
    /// inflated as it's read, so that no more of it is held than a piece. The pack's file is read through a file handle
    /// of the stream's own rather than its memory map, so that the pages of a large object don't stay with the process.
    /// An object that a pack holds as a delta is rebuilt in memory first, whole, as
    /// [`try_find()`](gix_object::Find::try_find()) rebuilds it, and the stream says so
    /// ([`Stream::held_in_memory()`]). Replacements apply as they do to a lookup.
    ///
    /// Every fault of the stored bytes is an error, of this call or of a read of the stream, and never a short read.
    /// Failures include [metadata](gix_error::Error::metadata()) `object_id` (hex text), and `path` (native path) for a
    /// pack's data file that can't be read.
    pub fn try_stream(&self, id: &gix_hash::oid) -> Result<Option<Stream>> {
        let context = || Message::new("Could not read object as a stream").with("object_id", id.to_string());
        let found = self.find_to_stream(id).or_raise(context)?;
        match found {
            None => Ok(None),
            Some(Found::Loose(stream)) => Ok(Some(stream)),
            Some(Found::Whole {
                pack,
                data_offset,
                kind,
                size,
            }) => {
                let file_context = || {
                    Message::new("Could not read pack data file")
                        .with("object_id", id.to_string())
                        .with("path", pack.as_path())
                };
                let mut file = std::fs::File::open(&pack).or_raise(file_context)?;
                file.seek(SeekFrom::Start(data_offset)).or_raise(file_context)?;
                let content = gix_zlib::stream::inflate::Content::new(BufReader::with_capacity(PIECE, file), size);
                Ok(Some(Stream::inflating(kind, size, content)))
            }
            Some(Found::Delta) => {
                let mut buf = Vec::new();
                let Some((kind, len)) = gix_object::Find::try_find(self, id, &mut buf)
                    .or_raise(context)?
                    .map(|data| (data.kind, data.data.len()))
                else {
                    return Ok(None);
                };
                // A lookup gives an object as all of the buffer that it rebuilt the object in.
                buf.truncate(len);
                Ok(Some(Stream::in_memory(kind, buf)))
            }
        }
    }

    /// Find `original`, or its replacement if it's replaced, in the packs and then in the loose object databases, loading
    /// new indices and asking the promisor once, as a lookup does.
    fn find_to_stream(&self, original: &gix_hash::oid) -> Result<Option<Found>> {
        let id = self.replaced(original);
        let mut snapshot = self.snapshot.borrow_mut();
        let mut fetched = false;
        'outer: loop {
            {
                let marker = snapshot.marker;
                for (idx, index) in snapshot.indices.iter_mut().enumerate() {
                    if let Some(handle::index_lookup::Outcome {
                        object_index: handle::IndexForObjectInPack { pack_id, pack_offset },
                        index_file: _,
                        pack: possibly_pack,
                    }) = index.lookup(id)?
                    {
                        let pack = match possibly_pack {
                            Some(pack) => pack,
                            None => match self.store.load_pack(pack_id, marker).or_error()? {
                                Some(pack) => {
                                    *possibly_pack = Some(pack);
                                    possibly_pack.as_deref().expect("just put it in")
                                }
                                None => {
                                    // The pack wasn't available anymore, so try another round with a fresh index.
                                    match self.store.load_one_index(self.index_ctx(snapshot.marker))? {
                                        Some(new_snapshot) => {
                                            *snapshot = new_snapshot;
                                            self.clear_cache();
                                            continue 'outer;
                                        }
                                        None => return Ok(None),
                                    }
                                }
                            },
                        };
                        let entry = pack.entry(pack_offset)?;
                        let found = match entry.header.as_kind() {
                            Some(kind) => Found::Whole {
                                pack: pack.path().to_owned(),
                                data_offset: entry.data_offset,
                                kind,
                                size: entry.decompressed_size,
                            },
                            None => Found::Delta,
                        };
                        if idx != 0 {
                            snapshot.indices.swap(0, idx);
                        }
                        return Ok(Some(found));
                    }
                }
            }

            for lodb in snapshot.loose_dbs.iter() {
                if let Some(stream) = lodb.try_stream(id)? {
                    return Ok(Some(Found::Loose(stream)));
                }
            }

            match self.store.load_one_index(self.index_ctx(snapshot.marker))? {
                Some(new_snapshot) => {
                    *snapshot = new_snapshot;
                    self.clear_cache();
                }
                None => {
                    // As a lookup does in a partial clone, ask the promisor for the object once, then look again.
                    if fetched || !self.fetch_missing_object(id, &mut snapshot)? {
                        return Ok(None);
                    }
                    fetched = true;
                }
            }
        }
    }
}

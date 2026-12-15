//! The most bytes that downloading objects of [proven sizes](ProvenSize) may take, as pillar 3 of trust-minimized Git
//! sets them.
//!
//! Compressed data can be a little larger than what it compresses, as with images and archives, which zlib can't
//! compress. So the caps of compressed data allow for zlib's worst case with its default window and memory settings,
//! [`deflate_bound()`]. Stock zlib stays within it at every compression level, and so do the loose objects and packs
//! that Git writes, while zlib with other settings can write about 13% more. That's why relays compress with zlib's
//! defaults.
//!
//! `gix-zlib` stays within the bound too, except at level 1. There `zlib-rs` compresses like zlib-ng's quick strategy,
//! with deflate's fixed Huffman codes only, so data that it can't compress grows by up to an eighth: by about 5.5% for
//! random data. So what a relay serves within these caps must not be compressed by `gix-zlib` at level 1, which
//! `gix-odb` uses for loose objects by default, as Git does.

use std::collections::BTreeMap;

use gix_error::{Result, bail};

use crate::ProvenSize;

/// The bytes of a SHA-1 pack's header and trailer: the 12-byte header and the 20-byte SHA-1 checksum.
pub const PACK_HEADER_AND_TRAILER_SHA1: u64 = 32;

/// The bytes of a SHA-256 pack's header and trailer: the 12-byte header and the 32-byte SHA-256 checksum.
pub const PACK_HEADER_AND_TRAILER_SHA256: u64 = 44;

/// The bytes of a SHA-1 pack's header and trailer, kept under its original name.
pub const PACK_HEADER_AND_TRAILER: u64 = PACK_HEADER_AND_TRAILER_SHA1;

/// The bytes of a pack's header and trailer for `hash_kind`: the 12-byte header and the hash checksum
/// (`32` bytes for SHA-1, `44` bytes for SHA-256).
pub fn pack_header_and_trailer(hash_kind: gix_hash::Kind) -> u64 {
    12 + hash_kind.len_in_bytes() as u64
}

/// The most bytes that a pack entry takes besides the compressed data of its object or delta.
///
/// The type and size of a whole object take up to 10 bytes. A delta also names its base, with an offset of up to 10
/// bytes or a hash of 20 bytes (SHA-1) or 32 bytes (SHA-256). That still fits, because Git keeps each delta under half
/// the size of its object minus the length of a hash.
pub const PACK_ENTRY_HEADER: u64 = 10;

/// The most bytes that an object adds to its content in a stream of objects: the size-proof line before it (up to 291
/// bytes for SHA-256 text or 139 bytes binary), its header line (up to 93 bytes for SHA-256), and the newline after
/// its content, as pillar 12 sends them.
pub const OBJECT_STREAM_OVERHEAD: u64 = 400;

/// The most bytes that zlib writes for `len` bytes with its default window and memory settings, at any compression
/// level, its header and checksum included: `len + (len >> 12) + (len >> 14) + (len >> 25) + 13`, as zlib's
/// `deflateBound()` computes it for these settings. `None` if that doesn't fit into 64 bits.
pub fn deflate_bound(len: u64) -> Option<u64> {
    len.checked_add((len >> 12) + (len >> 14) + (len >> 25) + 13)
}

/// The most bytes that the content of an object of the proven `size` may decompress to: its proven size.
pub fn content(size: ProvenSize) -> u64 {
    size.size()
}

/// The most bytes that an object of the proven `size` may take in Git's loose format, which compresses its header and
/// its content together.
pub fn loose_object(size: ProvenSize) -> u64 {
    bound(size.hashed_len())
}

/// The most bytes that a pack entry may take that holds an object of the proven `size`, whole or as a delta.
pub fn pack_entry(size: ProvenSize) -> u64 {
    entry(size.size())
}

/// The most bytes that a pack of `hash_kind` holding objects of the proven `sizes` may take: the caps of their
/// entries, and its header and trailer. `None` if that doesn't fit into 64 bits.
pub fn pack_for(hash_kind: gix_hash::Kind, sizes: impl IntoIterator<Item = ProvenSize>) -> Option<u64> {
    sizes
        .into_iter()
        .try_fold(pack_header_and_trailer(hash_kind), |cap, size| {
            cap.checked_add(pack_entry(size))
        })
}

/// The most bytes that a pack of objects of the proven `sizes` may take: the caps of their entries, and its header and
/// trailer. `None` if that doesn't fit into 64 bits.
///
/// The header and trailer length follows the hash kind of `sizes` (32 bytes for SHA-1, 44 bytes for SHA-256), using
/// the maximum if `sizes` mix hash kinds, or 32 bytes if `sizes` is empty.
pub fn pack(sizes: impl IntoIterator<Item = ProvenSize>) -> Option<u64> {
    let mut header_and_trailer = PACK_HEADER_AND_TRAILER_SHA1;
    let mut entries = 0_u64;
    for size in sizes {
        header_and_trailer = header_and_trailer.max(pack_header_and_trailer(size.hash_kind()));
        entries = entries.checked_add(pack_entry(size))?;
    }
    header_and_trailer.checked_add(entries)
}

/// The most bytes that a stream of objects of the proven `sizes` may take, each with its size-proof line, as pillar 12
/// sends them. `None` if that doesn't fit into 64 bits.
pub fn object_stream(sizes: impl IntoIterator<Item = ProvenSize>) -> Option<u64> {
    sizes
        .into_iter()
        .try_fold(0_u64, |cap, size| cap.checked_add(size.size() + OBJECT_STREAM_OVERHEAD))
}

/// The most bytes that a stream which may take `len` bytes may take when it's compressed on the connection. `None` if
/// that doesn't fit into 64 bits.
pub fn in_transit(len: u64) -> Option<u64> {
    deflate_bound(len)
}

/// What a pack entry may take, from the proven size of the object that it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryCaps {
    /// The most bytes that the entry's data may decompress to: the object's content, or its delta.
    pub data: u64,
    /// The most bytes that the entry may take in the pack, as [`pack_entry()`] has it.
    pub in_pack: u64,
}

/// The proven sizes of the objects that a pack is expected to hold and that haven't arrived yet, which decide what each
/// of its entries may take.
///
/// Before a pack arrives, the client checks the size proof of each object that it expects in the pack. Each entry must
/// then hold one of these objects, whole or as a delta, and the object's proven size caps the entry. Once the object
/// arrived and its hash was checked, it's no longer waiting.
#[derive(Debug, Clone, Default)]
pub struct Waiting {
    /// The number of waiting objects of each proven size.
    sizes: BTreeMap<u64, usize>,
}

impl Waiting {
    /// Wait for an object of the proven `size`.
    pub fn insert(&mut self, size: ProvenSize) {
        *self.sizes.entry(size.size()).or_default() += 1;
    }

    /// Stop waiting for an object of the proven `size`, which arrived. Return `false` if no object of that size was
    /// waiting.
    pub fn remove(&mut self, size: ProvenSize) -> bool {
        let Some(count) = self.sizes.get_mut(&size.size()) else {
            return false;
        };
        *count -= 1;
        if *count == 0 {
            self.sizes.remove(&size.size());
        }
        true
    }

    /// Whether no object is waiting.
    pub fn is_empty(&self) -> bool {
        self.sizes.is_empty()
    }

    /// What an entry may take that holds a whole object, whose header declares `size` bytes of content. An object of
    /// that proven size must be waiting.
    pub fn whole(&self, size: u64) -> Result<EntryCaps> {
        if !self.sizes.contains_key(&size) {
            bail!(
                "A pack entry holds an object of {size} bytes, while no object of that proven size is waiting"
                    .corrupted()
            );
        }
        Ok(EntryCaps {
            data: size,
            in_pack: entry(size),
        })
    }

    /// What a delta entry may take, whose header declares `delta_size` bytes of delta, and whose delta declares that it
    /// makes an object of `target_size` bytes, by pillar 3's rules for deltas:
    ///
    /// * an object of the proven size `target_size` must be waiting;
    /// * the delta must be at most `target_size` bytes long, and at most `delta_size` bytes of it are decompressed.
    ///
    /// The third rule is for the reader of the pack: the base of the delta must be an earlier entry of the same pack, or
    /// an object that the client holds and has checked.
    pub fn delta(&self, delta_size: u64, target_size: u64) -> Result<EntryCaps> {
        if !self.sizes.contains_key(&target_size) {
            bail!(
                "A delta makes an object of {target_size} bytes, while no object of that proven size is waiting"
                    .corrupted()
            );
        }
        if delta_size > target_size {
            bail!("A delta of {delta_size} bytes makes an object of only {target_size} bytes".corrupted());
        }
        Ok(EntryCaps {
            data: delta_size,
            in_pack: entry(target_size),
        })
    }
}

/// [`deflate_bound()`] of a length that SHA-1 or SHA-256 hashes, which leaves it room.
fn bound(len: u64) -> u64 {
    deflate_bound(len).expect("SHA-1 and SHA-256 hash at most an eighth of what fits into 64 bits")
}

/// The cap of a pack entry that holds an object of `size` bytes, a size that SHA-1 or SHA-256 hashes.
fn entry(size: u64) -> u64 {
    PACK_ENTRY_HEADER + bound(size)
}

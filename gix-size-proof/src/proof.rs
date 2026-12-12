use gix_error::{Result, bail};
use gix_hash::oid;
use gix_object::Kind;

/// The length of the blocks that SHA-1 hashes one at a time.
const BLOCK_LEN: usize = 64;

/// The state that SHA-1 starts from, the same for everything it hashes.
const INITIAL_STATE: [u32; 5] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];

/// The most bytes that SHA-1 hashes, as its padding holds their number of bits in 64 bits.
const MAX_HASHED_LEN: u64 = u64::MAX / 8;

/// The proof of the size of a Git object, which [`Proof::verify()`] checks against the object's SHA-1 hash.
///
/// For an object whose header and content together are L bytes long, it holds the state of SHA-1 after the first ⌊L/64⌋
/// blocks of 64 bytes, and the L mod 64 bytes that follow them. The last step of SHA-1 hashes these bytes with the
/// length L, so they give the object's hash only with its real size.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Proof {
    /// The state of SHA-1 after the whole blocks, as SHA-1 writes its result: five 32-bit words, big-endian.
    pub state: [u8; 20],
    /// The bytes after the whole blocks, fewer than 64.
    pub tail: Vec<u8>,
}

/// The size of an object's content, as its [`Proof`] proves it, which [caps](crate::cap) every download of the object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProvenSize {
    kind: Kind,
    size: u64,
    /// The number of bytes of the object's header and content, which SHA-1 hashes: at most [`MAX_HASHED_LEN`].
    hashed_len: u64,
}

impl Proof {
    /// Make the proof of the size of the object of `kind` whose content is `data`, as a relay that holds the object
    /// does.
    pub fn new(kind: Kind, data: &[u8]) -> Self {
        let header = gix_object::encode::loose_header(kind, data.len() as u64);
        let mut state = INITIAL_STATE;
        let mut tail = Vec::with_capacity(BLOCK_LEN);
        for mut bytes in [header.as_slice(), data] {
            if !tail.is_empty() {
                let missing = (BLOCK_LEN - tail.len()).min(bytes.len());
                tail.extend_from_slice(&bytes[..missing]);
                bytes = &bytes[missing..];
                let Ok(block) = <[u8; BLOCK_LEN]>::try_from(tail.as_slice()) else {
                    // The tail still isn't a whole block, so all of `bytes` went into it.
                    continue;
                };
                sha1::block_api::compress(&mut state, &[block]);
                tail.clear();
            }
            let (blocks, rest) = bytes.as_chunks::<BLOCK_LEN>();
            sha1::block_api::compress(&mut state, blocks);
            tail.extend_from_slice(rest);
        }
        Proof {
            state: to_bytes(state),
            tail,
        }
    }

    /// Check that the object with the SHA-1 hash `id` has `size` bytes of content, as the relay that sent this proof
    /// claims, if it's of `kind`, which the caller knows from where it found `id`. Return the size as proven.
    ///
    /// SHA-1 must hash the proof's tail to `id`, continuing from the proof's state, with the length of the header and
    /// content of an object of `kind` and `size` in its last step, so that no other size passes. A proof whose tail isn't
    /// as long as such an object leaves after its whole blocks is refused before that, and so is a size that SHA-1 can't
    /// hash. Hashes other than SHA-1 aren't supported.
    ///
    /// The proof doesn't prove the type: it proves how long the header and content are together. So for another type,
    /// the size that makes them as long passes as well, which is why the type must come from where `id` was found. No
    /// object of another type has `id`, which shows when the object arrives and is hashed with `kind`.
    pub fn verify(&self, id: &oid, kind: Kind, size: u64) -> Result<ProvenSize> {
        if id.kind() != gix_hash::Kind::Sha1 {
            bail!("Size proofs are for SHA-1 hashes only, and {id} isn't one".unsupported());
        }
        let Some(len) = hashed_len(kind, size) else {
            bail!(
                "No {kind} of {size} bytes has a SHA-1 hash, as SHA-1 hashes at most {MAX_HASHED_LEN} bytes"
                    .corrupted()
            );
        };
        let tail_len = (len % BLOCK_LEN as u64) as usize;
        if self.tail.len() != tail_len {
            bail!(
                "The size proof of {id} has {} bytes after its blocks, while a {kind} of {size} bytes leaves {tail_len}"
                    .corrupted(),
                self.tail.len()
            );
        }
        if len < BLOCK_LEN as u64 {
            if self.state != to_bytes(INITIAL_STATE) {
                bail!(
                    "The size proof of {id} has a non-initial SHA-1 state even though a {kind} of {size} bytes has no full blocks"
                        .corrupted()
                );
            }
            let expected_header = gix_object::encode::loose_header(kind, size);
            if !self.tail.starts_with(&expected_header) {
                bail!(
                    "The size proof of {id} does not start with the loose header for a {kind} of {size} bytes"
                        .corrupted()
                );
            }
        }

        // Pad the tail as SHA-1 pads what it hashes: with a 1 bit, then 0 bits up to the last 8 bytes of a block, which
        // hold the number of bits hashed. Where the tail leaves less room than that, the padding fills another block.
        let mut blocks = [[0; BLOCK_LEN]; 2];
        let num_blocks = if tail_len < BLOCK_LEN - 8 { 1 } else { 2 };
        let padded = &mut blocks.as_flattened_mut()[..num_blocks * BLOCK_LEN];
        padded[..tail_len].copy_from_slice(&self.tail);
        padded[tail_len] = 0x80;
        let bits_at = padded.len() - 8;
        padded[bits_at..].copy_from_slice(&(len * 8).to_be_bytes());
        let mut state = from_bytes(self.state);
        sha1::block_api::compress(&mut state, &blocks[..num_blocks]);
        if to_bytes(state).as_slice() != id.as_bytes() {
            bail!(
                "The size proof of {id} doesn't hash to it, so {id} isn't the hash of a {kind} of {size} bytes"
                    .corrupted()
            );
        }
        Ok(ProvenSize {
            kind,
            size,
            hashed_len: len,
        })
    }
}

impl ProvenSize {
    /// The type of the object, as the caller of [`Proof::verify()`] knew it.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The number of bytes of the object's content.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The number of bytes of the object's `<type> <size>\0` header and content, which SHA-1 hashes.
    pub(crate) fn hashed_len(&self) -> u64 {
        self.hashed_len
    }
}

/// The number of bytes that SHA-1 hashes for an object of `kind` and `size`, its header and its content, or `None` if
/// SHA-1 can't hash that many.
fn hashed_len(kind: Kind, size: u64) -> Option<u64> {
    let header_len = gix_object::encode::loose_header(kind, size).len() as u64;
    header_len.checked_add(size).filter(|&len| len <= MAX_HASHED_LEN)
}

/// The bytes of the SHA-1 `state`, as SHA-1 writes its result.
fn to_bytes(state: [u32; 5]) -> [u8; 20] {
    let mut bytes = [0; 20];
    for (chunk, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    bytes
}

/// The SHA-1 state that `bytes` hold, as SHA-1 writes its result.
fn from_bytes(bytes: [u8; 20]) -> [u32; 5] {
    let mut state = [0; 5];
    for (word, chunk) in state.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *word = u32::from_be_bytes(*chunk);
    }
    state
}

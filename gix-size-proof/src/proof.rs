use gix_error::{Result, bail};
use gix_hash::oid;
use gix_object::Kind;

/// The length of the blocks that SHA-1 and SHA-256 hash one at a time.
const BLOCK_LEN: usize = 64;

/// The state that SHA-1 starts from, the same for everything it hashes.
const SHA1_INITIAL_STATE: [u32; 5] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];

/// The state that SHA-256 starts from, the same for everything it hashes.
const SHA256_INITIAL_STATE: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

/// The most bytes that SHA-1 or SHA-256 hashes, as their padding holds the number of bits in 64 bits.
const MAX_HASHED_LEN: u64 = u64::MAX / 8;

/// The intermediate hash state before the last block(s) of a Git object, encoded as big-endian 32-bit words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    /// SHA-1 intermediate state: five 32-bit big-endian words (20 bytes).
    Sha1([u8; 20]),
    /// SHA-256 intermediate state: eight 32-bit big-endian words (32 bytes).
    Sha256([u8; 32]),
}

impl State {
    /// The hash algorithm that this state belongs to.
    pub fn kind(&self) -> gix_hash::Kind {
        match self {
            Self::Sha1(_) => gix_hash::Kind::Sha1,
            Self::Sha256(_) => gix_hash::Kind::Sha256,
        }
    }

    /// The raw big-endian state bytes: 20 bytes for SHA-1, 32 bytes for SHA-256.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Sha1(bytes) => bytes,
            Self::Sha256(bytes) => bytes,
        }
    }

    /// Construct a [`State`] for `kind` from its raw big-endian `bytes`, rejecting any length mismatch as corrupted.
    pub fn from_bytes(kind: gix_hash::Kind, bytes: &[u8]) -> Result<Self> {
        match kind {
            gix_hash::Kind::Sha1 => {
                let Ok(arr) = <[u8; 20]>::try_from(bytes) else {
                    bail!(
                        "A SHA-1 size-proof state must be 20 bytes, got {}".corrupted(),
                        bytes.len()
                    );
                };
                Ok(Self::Sha1(arr))
            }
            gix_hash::Kind::Sha256 => {
                let Ok(arr) = <[u8; 32]>::try_from(bytes) else {
                    bail!(
                        "A SHA-256 size-proof state must be 32 bytes, got {}".corrupted(),
                        bytes.len()
                    );
                };
                Ok(Self::Sha256(arr))
            }
            _ => bail!("Size proofs don't support hash kind {kind}".unsupported()),
        }
    }
}

/// The proof of the size of a Git object, which [`Proof::verify()`] checks against the object's SHA-1 or SHA-256 hash.
///
/// For an object whose header and content together are L bytes long, it holds the hash state after the first ⌊L/64⌋
/// blocks of 64 bytes, and the L mod 64 bytes that follow them. The last step of SHA-1 or SHA-256 hashes these bytes
/// with the length L, so they give the object's hash only with its real size.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Proof {
    /// The hash state after the whole blocks, as the hash algorithm writes its result: five 32-bit big-endian words
    /// (20 bytes) for SHA-1, or eight 32-bit big-endian words (32 bytes) for SHA-256.
    pub state: State,
    /// The bytes after the whole blocks, fewer than 64.
    pub tail: Vec<u8>,
}

/// The size of an object's content, as its [`Proof`] proves it, which [caps](crate::cap) every download of the object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProvenSize {
    hash_kind: gix_hash::Kind,
    kind: Kind,
    size: u64,
    /// The number of bytes of the object's header and content, which the hash algorithm hashes: at most
    /// [`MAX_HASHED_LEN`].
    hashed_len: u64,
}

/// Streaming builder for a [`Proof`], feeding an object's content a piece at a time without buffering large files in
/// memory.
#[derive(Debug, Clone)]
pub struct ProofBuilder {
    state: BuilderState,
    tail: Vec<u8>,
}

#[derive(Debug, Clone)]
enum BuilderState {
    Sha1([u32; 5]),
    Sha256([u32; 8]),
}

impl ProofBuilder {
    /// Start building a size proof for an object of `kind` and `size` bytes hashed with `hash_kind`.
    pub fn new(hash_kind: gix_hash::Kind, kind: Kind, size: u64) -> Self {
        let state = match hash_kind {
            gix_hash::Kind::Sha1 => BuilderState::Sha1(SHA1_INITIAL_STATE),
            gix_hash::Kind::Sha256 => BuilderState::Sha256(SHA256_INITIAL_STATE),
            _ => unreachable!("unsupported hash kind: {hash_kind}"),
        };
        let mut builder = Self {
            state,
            tail: Vec::with_capacity(BLOCK_LEN),
        };
        let header = gix_object::encode::loose_header(kind, size);
        builder.update(header.as_slice());
        builder
    }

    /// Feed the next slice of the object's content bytes into the builder.
    pub fn update(&mut self, bytes: &[u8]) {
        match &mut self.state {
            BuilderState::Sha1(state) => feed_slice(&mut self.tail, bytes, |blocks| {
                sha1::block_api::compress(state, blocks);
            }),
            BuilderState::Sha256(state) => feed_slice(&mut self.tail, bytes, |blocks| {
                sha2::block_api::compress256(state, blocks);
            }),
        }
    }

    /// Finish building and return the resulting [`Proof`].
    pub fn finish(self) -> Proof {
        let state = match self.state {
            BuilderState::Sha1(state) => State::Sha1(sha1_to_bytes(state)),
            BuilderState::Sha256(state) => State::Sha256(sha256_to_bytes(state)),
        };
        Proof { state, tail: self.tail }
    }
}

impl Proof {
    /// Start a streaming [`ProofBuilder`] for an object of `kind` and `size` bytes using `hash_kind`.
    pub fn builder(hash_kind: gix_hash::Kind, kind: Kind, size: u64) -> ProofBuilder {
        ProofBuilder::new(hash_kind, kind, size)
    }

    /// Make the proof of the size of the object of `kind` whose content is `data`, using `hash_kind`, as a relay that
    /// holds the object does.
    pub fn new(hash_kind: gix_hash::Kind, kind: Kind, data: &[u8]) -> Self {
        let mut builder = ProofBuilder::new(hash_kind, kind, data.len() as u64);
        builder.update(data);
        builder.finish()
    }

    /// Make a SHA-1 size proof for the object of `kind` whose content is `data`.
    pub fn sha1(kind: Kind, data: &[u8]) -> Self {
        Self::new(gix_hash::Kind::Sha1, kind, data)
    }

    /// Make a SHA-256 size proof for the object of `kind` whose content is `data`.
    pub fn sha256(kind: Kind, data: &[u8]) -> Self {
        Self::new(gix_hash::Kind::Sha256, kind, data)
    }

    /// The hash algorithm that this proof was built for.
    pub fn hash_kind(&self) -> gix_hash::Kind {
        self.state.kind()
    }

    /// Serialize this proof as raw bytes: `state.as_bytes() || tail` (20..=83 bytes for SHA-1, 32..=95 bytes for
    /// SHA-256).
    pub fn to_bytes(&self) -> Vec<u8> {
        let state = self.state.as_bytes();
        let mut out = Vec::with_capacity(state.len() + self.tail.len());
        out.extend_from_slice(state);
        out.extend_from_slice(&self.tail);
        out
    }

    /// Parse a proof serialized by [`Proof::to_bytes()`] for `hash_kind`, rejecting short inputs or tails of 64 or
    /// more bytes as corrupted.
    pub fn from_bytes(hash_kind: gix_hash::Kind, bytes: &[u8]) -> Result<Self> {
        let state_len = hash_kind.len_in_bytes();
        if bytes.len() < state_len {
            bail!(
                "A {hash_kind} size proof must be at least {state_len} bytes, got {}".corrupted(),
                bytes.len()
            );
        }
        let (state_bytes, tail_bytes) = bytes.split_at(state_len);
        if tail_bytes.len() >= BLOCK_LEN {
            bail!(
                "A {hash_kind} size proof tail must be fewer than {BLOCK_LEN} bytes, got {}".corrupted(),
                tail_bytes.len()
            );
        }
        let state = State::from_bytes(hash_kind, state_bytes)?;
        Ok(Self {
            state,
            tail: tail_bytes.to_vec(),
        })
    }

    /// Check that the object with the hash `id` has `size` bytes of content, as the relay that sent this proof claims,
    /// if it's of `kind`, which the caller knows from where it found `id`. Return the size as proven.
    ///
    /// The hash algorithm of `id` must match this proof's [`State`], and must hash the proof's tail to `id`,
    /// continuing from the proof's state, with the length of the header and content of an object of `kind` and `size`
    /// in its last step, so that no other size passes. A mismatched algorithm, a tail whose length isn't what such an
    /// object leaves after its whole blocks, or a size that the hash algorithm can't hash are refused as corrupted.
    ///
    /// The proof doesn't prove the type: it proves how long the header and content are together. So for another type,
    /// the size that makes them as long passes as well, which is why the type must come from where `id` was found. No
    /// object of another type has `id`, which shows when the object arrives and is hashed with `kind`.
    pub fn verify(&self, id: &oid, kind: Kind, size: u64) -> Result<ProvenSize> {
        let hash_kind = id.kind();
        if self.state.kind() != hash_kind {
            bail!(
                "The size proof of {id} uses {}, while the object hash is {hash_kind}".corrupted(),
                self.state.kind()
            );
        }
        let Some(len) = hashed_len(kind, size) else {
            bail!(
                "No {kind} of {size} bytes has a {hash_kind} hash, as {hash_kind} hashes at most {MAX_HASHED_LEN} bytes"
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

        // Pad the tail as SHA-1 and SHA-256 pad what they hash: with a 1 bit, then 0 bits up to the last 8 bytes of a
        // block, which hold the number of bits hashed. Where the tail leaves less room than that, the padding fills
        // another block.
        let mut blocks = [[0; BLOCK_LEN]; 2];
        let num_blocks = if tail_len < BLOCK_LEN - 8 { 1 } else { 2 };
        let padded = &mut blocks.as_flattened_mut()[..num_blocks * BLOCK_LEN];
        padded[..tail_len].copy_from_slice(&self.tail);
        padded[tail_len] = 0x80;
        let bits_at = padded.len() - 8;
        padded[bits_at..].copy_from_slice(&(len * 8).to_be_bytes());

        let matches = match self.state {
            State::Sha1(bytes) => {
                let mut state = sha1_from_bytes(bytes);
                sha1::block_api::compress(&mut state, &blocks[..num_blocks]);
                sha1_to_bytes(state).as_slice() == id.as_bytes()
            }
            State::Sha256(bytes) => {
                let mut state = sha256_from_bytes(bytes);
                sha2::block_api::compress256(&mut state, &blocks[..num_blocks]);
                sha256_to_bytes(state).as_slice() == id.as_bytes()
            }
        };
        if !matches {
            bail!(
                "The size proof of {id} doesn't hash to it, so {id} isn't the hash of a {kind} of {size} bytes"
                    .corrupted()
            );
        }
        Ok(ProvenSize {
            hash_kind,
            kind,
            size,
            hashed_len: len,
        })
    }
}

impl ProvenSize {
    /// The hash algorithm of the object whose size was proven.
    pub fn hash_kind(&self) -> gix_hash::Kind {
        self.hash_kind
    }

    /// The type of the object, as the caller of [`Proof::verify()`] knew it.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The number of bytes of the object's content.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The number of bytes of the object's `<type> <size>\0` header and content, which the hash algorithm hashes.
    pub(crate) fn hashed_len(&self) -> u64 {
        self.hashed_len
    }
}

/// Compress all complete 64-byte blocks across `tail` and `bytes`, leaving trailing bytes (fewer than 64) in `tail`.
fn feed_slice(tail: &mut Vec<u8>, mut bytes: &[u8], mut compress: impl FnMut(&[[u8; BLOCK_LEN]])) {
    if !tail.is_empty() {
        let missing = (BLOCK_LEN - tail.len()).min(bytes.len());
        tail.extend_from_slice(&bytes[..missing]);
        bytes = &bytes[missing..];
        let Ok(block) = <[u8; BLOCK_LEN]>::try_from(tail.as_slice()) else {
            // The tail still isn't a whole block, so all of `bytes` went into it.
            return;
        };
        compress(&[block]);
        tail.clear();
    }
    let (blocks, rest) = bytes.as_chunks::<BLOCK_LEN>();
    if !blocks.is_empty() {
        compress(blocks);
    }
    tail.extend_from_slice(rest);
}

/// The number of bytes that SHA-1 or SHA-256 hashes for an object of `kind` and `size`, its header and its content, or
/// `None` if it can't hash that many.
fn hashed_len(kind: Kind, size: u64) -> Option<u64> {
    let header_len = gix_object::encode::loose_header(kind, size).len() as u64;
    header_len.checked_add(size).filter(|&len| len <= MAX_HASHED_LEN)
}

/// The bytes of the SHA-1 `state`, as SHA-1 writes its result.
fn sha1_to_bytes(state: [u32; 5]) -> [u8; 20] {
    let mut bytes = [0; 20];
    for (chunk, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *chunk = word.to_be_bytes();
    }
    bytes
}

/// The SHA-1 state that `bytes` hold, as SHA-1 writes its result.
fn sha1_from_bytes(bytes: [u8; 20]) -> [u32; 5] {
    let mut state = [0; 5];
    for (word, chunk) in state.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *word = u32::from_be_bytes(*chunk);
    }
    state
}

/// The bytes of the SHA-256 `state`, as SHA-256 writes its result.
fn sha256_to_bytes(state: [u32; 8]) -> [u8; 32] {
    let mut bytes = [0; 32];
    for (chunk, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *chunk = word.to_be_bytes();
    }
    bytes
}

/// The SHA-256 state that `bytes` hold, as SHA-256 writes its result.
fn sha256_from_bytes(bytes: [u8; 32]) -> [u32; 8] {
    let mut state = [0; 8];
    for (word, chunk) in state.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *word = u32::from_be_bytes(*chunk);
    }
    state
}

//! Proofs are checked against the hashes that `gix-hash` computes (with collision detection for SHA-1), and the caps
//! against the loose objects and packs that Git writes, and the zlib streams that `gix-zlib` writes, of random data,
//! which zlib can't compress.

use gix_hash::ObjectId;
use gix_object::Kind;
use gix_size_proof::{Proof, ProvenSize};
use gix_testtools::TestResult;

mod cap;
mod proof;

/// `len` bytes that look random, the same for each `seed` on every run.
fn random_bytes(len: usize, seed: u64) -> Vec<u8> {
    // SplitMix64, whose output passes statistical tests of randomness, so zlib can't compress it.
    let mut state = seed;
    let mut bytes = Vec::with_capacity(len + 8);
    while bytes.len() < len {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut word = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        word = (word ^ (word >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        bytes.extend_from_slice(&(word ^ (word >> 31)).to_le_bytes());
    }
    bytes.truncate(len);
    bytes
}

/// The hash of the object of `kind` with `content` under `hash_kind`, computed with collision detection for SHA-1.
fn object_id_for(hash_kind: gix_hash::Kind, kind: Kind, content: &[u8]) -> TestResult<ObjectId> {
    Ok(gix_object::compute_hash(hash_kind, kind, content)?)
}

/// The SHA-1 hash of the object of `kind` with `content`, computed with collision detection.
fn object_id(kind: Kind, content: &[u8]) -> TestResult<ObjectId> {
    object_id_for(gix_hash::Kind::Sha1, kind, content)
}

/// The proven size of the object of `kind` with `content` under `hash_kind`, as a client gets it from its proof.
fn proven_for(hash_kind: gix_hash::Kind, kind: Kind, content: &[u8]) -> TestResult<ProvenSize> {
    let id = object_id_for(hash_kind, kind, content)?;
    Ok(Proof::new(hash_kind, kind, content).verify(&id, kind, content.len() as u64)?)
}

/// The SHA-1 proven size of the object of `kind` with `content`, as a client gets it from the object's proof.
fn proven(kind: Kind, content: &[u8]) -> TestResult<ProvenSize> {
    proven_for(gix_hash::Kind::Sha1, kind, content)
}

//! Prove the sizes of Git objects from their SHA-1 hashes, and cap what downloading them may take, as pillar 3 of
//! trust-minimized Git specifies.
//!
//! Git's trees don't record the sizes of the objects they list, but an object's SHA-1 hash pins its size. SHA-1 hashes
//! the object's `<type> <size>\0` header and its content 64 bytes at a time, each step continuing from the state that
//! the step before left, and the length of all of it goes into the last step. A [`Proof`] holds the state before the
//! last step and the bytes that the last step hashes: at most 83 bytes, whatever the size of the object.
//!
//! * A relay that holds an object makes its proof with [`Proof::new()`].
//! * A client checks the proof with [`Proof::verify()`], against the hash of the object, the type that it expects from
//!   where it found the hash, and the size that the relay claims, before it downloads any of the object. That gives the
//!   object's [`ProvenSize`], which [caps](cap) every download of the object.
//!
//! Checking a proof runs SHA-1's compression function from the `sha1` crate, which doesn't detect collisions. That's the
//! one place where plain SHA-1 is used: a proof only tells how long an object is, and the object itself is hashed with
//! collision detection, like every object, once it arrives. Proofs are for SHA-1 hashes only.
#![deny(unsafe_code, missing_docs)]

pub mod cap;
mod proof;

pub use proof::{Proof, ProvenSize};

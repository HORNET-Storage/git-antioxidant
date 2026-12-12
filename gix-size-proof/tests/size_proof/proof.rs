//! Proofs have the lengths that pillar 3 measured, prove the real size of an object, and nothing else.

use gix_object::Kind;
use gix_size_proof::Proof;
use gix_testtools::TestResult;

use crate::{object_id, random_bytes};

/// The number of bytes that SHA-1 hashes for an object of `kind` and `size`: its header and its content.
fn hashed_len(kind: Kind, size: u64) -> u64 {
    gix_object::encode::loose_header(kind, size).len() as u64 + size
}

#[test]
fn proofs_are_as_long_as_pillar_3_measured() -> TestResult {
    let large = random_bytes(2_109_497, 1);
    let proof = Proof::new(Kind::Blob, &large);
    assert_eq!(
        proof.state.len() + proof.tail.len(),
        26,
        "the proof of the 2.1 MB file of pillar 3 is a state and the last 6 bytes"
    );
    let blob_id = object_id(Kind::Blob, &large)?;
    assert_eq!(
        proof.verify(&blob_id, Kind::Blob, 2_109_497)?.size(),
        2_109_497,
        "the proof proves the size of the file"
    );

    let small = random_bytes(29, 2);
    let proof = Proof::new(Kind::Blob, &small);
    assert_eq!(
        proof.state.len() + proof.tail.len(),
        57,
        "the proof of a 29-byte file is 57 bytes long, as pillar 3 measured"
    );
    assert_eq!(
        proof.tail,
        [b"blob 29\0".as_slice(), &small].concat(),
        "a file that fits into the last block is all in its proof"
    );
    let blob_id = object_id(Kind::Blob, &small)?;
    assert_eq!(
        proof.verify(&blob_id, Kind::Blob, 29)?.size(),
        29,
        "the proof proves the size of the file"
    );
    Ok(())
}

#[test]
fn claims_one_byte_off_and_of_50_gb_are_refused() -> TestResult {
    let content = random_bytes(2_109_497, 1);
    let blob_id = object_id(Kind::Blob, &content)?;
    let proof = Proof::new(Kind::Blob, &content);
    for claim in [2_109_496, 2_109_498, 50_000_000_000] {
        let err = proof
            .verify(&blob_id, Kind::Blob, claim)
            .expect_err("the claim isn't the size of the file");
        assert!(
            err.is_corrupted(),
            "a false claim of {claim} bytes is the relay's fault: {err}"
        );

        let mut forged = proof.clone();
        forged.tail.resize((hashed_len(Kind::Blob, claim) % 64) as usize, 0);
        let err = forged
            .verify(&blob_id, Kind::Blob, claim)
            .expect_err("the claim isn't the size of the file");
        assert!(
            err.to_string().contains("doesn't hash to it"),
            "a tail as long as {claim} bytes leave still gives another hash, as the length goes into the last step: {err}"
        );
    }
    Ok(())
}

#[test]
fn every_length_of_the_tail_is_proven_for_every_kind() -> TestResult {
    let initial_state = [
        0x67, 0x45, 0x23, 0x01, 0xef, 0xcd, 0xab, 0x89, 0x98, 0xba, 0xdc, 0xfe, 0x10, 0x32, 0x54, 0x76, 0xc3, 0xd2,
        0xe1, 0xf0,
    ];
    for kind in [Kind::Blob, Kind::Tree, Kind::Commit, Kind::Tag] {
        // Up to three blocks, so that every length of the tail occurs, with the padding in one block and in two.
        for size in 0..200_u64 {
            let content = random_bytes(size as usize, size);
            let id = object_id(kind, &content)?;
            let proof = Proof::new(kind, &content);
            let len = hashed_len(kind, size);
            assert_eq!(
                proof.tail.len() as u64,
                len % 64,
                "a {kind} of {size} bytes: the tail is what follows the whole blocks"
            );
            assert_eq!(
                proof.verify(&id, kind, size)?.size(),
                size,
                "a {kind} of {size} bytes: the proof proves its size"
            );
            assert_eq!(
                proof.verify(&id, kind, size)?.kind(),
                kind,
                "a {kind} of {size} bytes: the proof proves its size for its kind"
            );
            assert!(
                proof.verify(&id, kind, size + 64).is_err(),
                "a {kind} of {size} bytes: the proof doesn't prove 64 bytes more, whose tail can be as long"
            );
            if len < 64 {
                assert_eq!(
                    proof.state, initial_state,
                    "a {kind} of {size} bytes: without a whole block, the state is the one SHA-1 starts from"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn changed_proofs_and_proofs_of_other_objects_are_refused() -> TestResult {
    let content = random_bytes(1000, 7);
    let blob_id = object_id(Kind::Blob, &content)?;
    let proof = Proof::new(Kind::Blob, &content);
    let mut changed_state = proof.clone();
    changed_state.state[0] ^= 1;
    let mut changed_tail = proof.clone();
    changed_tail.tail[0] ^= 1;
    for (changed, what) in [(changed_state, "state"), (changed_tail, "tail")] {
        assert!(
            changed.verify(&blob_id, Kind::Blob, 1000).is_err(),
            "a changed {what} gives another hash"
        );
    }
    let other_blob_id = object_id(Kind::Blob, &random_bytes(1000, 8))?;
    assert!(
        proof.verify(&other_blob_id, Kind::Blob, 1000).is_err(),
        "the proof of another blob of the same size proves nothing"
    );
    Ok(())
}

#[test]
fn a_proof_proves_the_length_that_sha1_hashes_and_not_the_type() -> TestResult {
    let content = random_bytes(1000, 7);
    let blob_id = object_id(Kind::Blob, &content)?;
    let proof = Proof::new(Kind::Blob, &content);
    // The header is in the blocks that the state stands for, so the proof can't tell the type. For another type, the
    // size whose header and content are as long passes as well, but no object of another type has the hash, which the
    // client checks when the object arrives.
    assert_eq!(
        proof.verify(&blob_id, Kind::Tree, 1000)?.size(),
        1000,
        "a tree of the same size has a header of the same length"
    );
    assert_eq!(
        proof.verify(&blob_id, Kind::Commit, 999)?.size(),
        999,
        "`commit 999` is as long as `blob 1000`"
    );
    Ok(())
}

#[test]
fn sizes_that_sha1_does_not_hash_are_refused() -> TestResult {
    let blob_id = object_id(Kind::Blob, b"")?;
    let proof = Proof::new(Kind::Blob, b"");
    for size in [u64::MAX / 8, u64::MAX] {
        let err = proof
            .verify(&blob_id, Kind::Blob, size)
            .expect_err("SHA-1 hashes fewer than 2^64 bits");
        assert!(err.is_corrupted(), "no object has {size} bytes: {err}");
    }
    Ok(())
}

#[test]
fn single_block_proof_checks_initial_state_and_loose_header() -> TestResult {
    let empty_tree = object_id(Kind::Tree, b"")?;
    let tree_proof = Proof::new(Kind::Tree, b"");
    let err = tree_proof
        .verify(&empty_tree, Kind::Blob, 0)
        .expect_err("a <64-byte proof for a tree must not verify as a blob");
    assert!(err.is_corrupted(), "wrong kind header must be rejected: {err}");

    let empty_commit = object_id(Kind::Commit, b"")?;
    let commit_proof = Proof::new(Kind::Commit, b"");
    let err = commit_proof
        .verify(&empty_commit, Kind::Blob, 2)
        .expect_err("`commit 0\\0` must not verify as `blob 2\\0`");
    assert!(err.is_corrupted(), "forged kind/size header must be rejected: {err}");

    let mut bad_state = Proof::new(Kind::Blob, b"hi");
    let hi_id = object_id(Kind::Blob, b"hi")?;
    bad_state.state[0] ^= 1;
    let err = bad_state
        .verify(&hi_id, Kind::Blob, 2)
        .expect_err("non-initial state must be rejected for single-block objects");
    assert!(err.is_corrupted(), "non-initial state must be rejected: {err}");
    Ok(())
}

#[test]
fn hashes_other_than_sha1_are_not_supported() {
    let blob_id = gix_hash::ObjectId::empty_blob(gix_hash::Kind::Sha256);
    let err = Proof::new(Kind::Blob, b"")
        .verify(&blob_id, Kind::Blob, 0)
        .expect_err("proofs are for SHA-1 only");
    assert!(err.is_unsupported(), "a SHA-256 hash is refused as unsupported: {err}");
}
